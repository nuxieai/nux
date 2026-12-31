//! Verification-only `wasm32-unknown-unknown` binary exposing `nux-bundle-verify`
//! with zero host imports and zero signing / RNG dependencies.
//!
//! Built via `tools/nuxie-editor/crates/nux-bundle-verify/scripts/build-wasm.sh`
//! against `:nux-bundle-verify__product` (`crate_features = []`, no `sign`
//! feature) so browsers, Node.js, and Cloudflare Workers execute the identical
//! cofactorless `ed25519-dalek` strict verifier, strict JSON parser, and
//! bounded `.nux` archive verifier used by `nux` CLI, iOS, and Android.
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]

#[cfg(all(target_arch = "wasm32", feature = "sign"))]
compile_error!("nux_bundle_verify_wasm must be compiled verify-only without the `sign` feature");

use std::alloc::{Layout, alloc, dealloc};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt::Write as _;

use nux_bundle_verify::__wasm_json::{
    JsonObject, JsonValue, json_escape_string, parse_strict_json,
};
use nux_bundle_verify::{
    DEFAULT_CLOCK_SKEW_SECS, MAX_PINNED_KEYS, MAX_SAFE_JSON_INTEGER, ManifestAsset,
    ManifestExportedOperation, ManifestFile,
    ManifestLockedPackage, ManifestSizePolicy, ParsedManifest, PinnedKey, PublicKey,
    VerifiedSignature, VerifyError, VerifyPolicy, decode_signature_base64_strict, parse_manifest,
    parse_manifest_with_size_policy, parse_rfc3339_utc_secs, sha256_hex, validate_relative_path,
    validate_strict_json, verify_and_extract_archive_bundle,
    verify_and_extract_unsigned_archive_bundle, verify_ed25519_strict, verify_file_bytes,
    verify_manifest_signature, verify_shader_bytes, verify_signed_manifest,
};
use sha2::{Digest as _, Sha256};

type OutMap = BTreeMap<String, OutValue>;

enum OutValue {
    Bool(bool),
    U64(u64),
    I64(i64),
    String(String),
    RawJson(String),
    Array(Vec<OutValue>),
    Object(OutMap),
}

impl From<bool> for OutValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<u64> for OutValue {
    fn from(value: u64) -> Self {
        Self::U64(value)
    }
}

impl From<u32> for OutValue {
    fn from(value: u32) -> Self {
        Self::U64(u64::from(value))
    }
}

impl From<usize> for OutValue {
    fn from(value: usize) -> Self {
        Self::U64(value as u64)
    }
}

impl From<i64> for OutValue {
    fn from(value: i64) -> Self {
        Self::I64(value)
    }
}

impl From<String> for OutValue {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl From<&str> for OutValue {
    fn from(value: &str) -> Self {
        Self::String(value.to_owned())
    }
}

impl From<&String> for OutValue {
    fn from(value: &String) -> Self {
        Self::String(value.clone())
    }
}

impl From<Vec<String>> for OutValue {
    fn from(values: Vec<String>) -> Self {
        Self::Array(values.into_iter().map(OutValue::String).collect())
    }
}

impl From<Vec<OutValue>> for OutValue {
    fn from(values: Vec<OutValue>) -> Self {
        Self::Array(values)
    }
}

impl From<OutMap> for OutValue {
    fn from(map: OutMap) -> Self {
        Self::Object(map)
    }
}

macro_rules! out_obj {
    () => {{
        OutValue::Object(OutMap::new())
    }};
    ($($key:literal : $val:expr),+ $(,)?) => {{
        let mut map = OutMap::new();
        $(
            map.insert($key.to_owned(), OutValue::from($val));
        )+
        OutValue::Object(map)
    }};
}

fn write_out_value(val: &OutValue, out: &mut String) {
    match val {
        OutValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        OutValue::U64(n) => {
            let _ = write!(out, "{n}");
        }
        OutValue::I64(n) => {
            let _ = write!(out, "{n}");
        }
        OutValue::String(s) => out.push_str(&json_escape_string(s)),
        OutValue::RawJson(raw) => out.push_str(raw),
        OutValue::Array(items) => {
            out.push('[');
            for (idx, item) in items.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                write_out_value(item, out);
            }
            out.push(']');
        }
        OutValue::Object(map) => {
            out.push('{');
            for (idx, (key, value)) in map.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                out.push_str(&json_escape_string(key));
                out.push(':');
                write_out_value(value, out);
            }
            out.push('}');
        }
    }
}

const MAX_OPEN_ARCHIVES: usize = 32;
const MAX_OPEN_HASHERS: usize = 16;
const ZERO_LEN_SENTINEL: usize = 1;

struct Sha256Stream {
    hasher: Sha256,
    total_bytes: u64,
}

struct WasmState {
    last_json: Vec<u8>,
    last_bin: Vec<u8>,
    next_handle: u32,
    archives: BTreeMap<u32, BTreeMap<String, Vec<u8>>>,
    next_hasher_handle: u32,
    hashers: BTreeMap<u32, Sha256Stream>,
}

impl WasmState {
    const fn new() -> Self {
        Self {
            last_json: Vec::new(),
            last_bin: Vec::new(),
            next_handle: 1,
            archives: BTreeMap::new(),
            next_hasher_handle: 1,
            hashers: BTreeMap::new(),
        }
    }
}

thread_local! {
    static STATE: RefCell<WasmState> = const { RefCell::new(WasmState::new()) };
}

fn main() {}

#[unsafe(no_mangle)]
pub extern "C" fn nux_wasm_has_sign_feature() -> u32 {
    u32::from(cfg!(feature = "sign"))
}

#[unsafe(no_mangle)]
pub extern "C" fn nux_wasm_alloc(len: usize) -> *mut u8 {
    if len == 0 {
        return ZERO_LEN_SENTINEL as *mut u8;
    }
    let Ok(layout) = Layout::from_size_align(len, 1) else {
        return std::ptr::null_mut();
    };
    // SAFETY: `len > 0` and alignment is 1 (valid power of two).
    unsafe { alloc(layout) }
}

#[unsafe(no_mangle)]
pub extern "C" fn nux_wasm_dealloc(ptr: *mut u8, len: usize) {
    if len == 0 || ptr.is_null() || ptr as usize == ZERO_LEN_SENTINEL {
        return;
    }
    if let Ok(layout) = Layout::from_size_align(len, 1) {
        // SAFETY: `ptr` and `len` originate from a matching `nux_wasm_alloc(len)`.
        unsafe { dealloc(ptr, layout) };
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn nux_wasm_result_ptr() -> *const u8 {
    STATE.with(|cell| cell.borrow().last_json.as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn nux_wasm_result_len() -> usize {
    STATE.with(|cell| cell.borrow().last_json.len())
}

#[unsafe(no_mangle)]
pub extern "C" fn nux_wasm_bin_ptr() -> *const u8 {
    STATE.with(|cell| cell.borrow().last_bin.as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn nux_wasm_bin_len() -> usize {
    STATE.with(|cell| cell.borrow().last_bin.len())
}

#[unsafe(no_mangle)]
pub extern "C" fn nux_wasm_clear_buffers() {
    STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        state.last_json.clear();
        state.last_json.shrink_to_fit();
        state.last_bin.clear();
        state.last_bin.shrink_to_fit();
    });
}

fn slice_from_raw<'a>(ptr: *const u8, len: usize) -> Result<&'a [u8], VerifyError> {
    if len == 0 {
        return Ok(&[]);
    }
    if ptr.is_null() {
        return Err(VerifyError::InvalidManifest("null input pointer".to_owned()));
    }
    // SAFETY: The JS host allocates linear memory via `nux_wasm_alloc(len)` and
    // keeps the buffer alive for the synchronous duration of the exported call.
    Ok(unsafe { std::slice::from_raw_parts(ptr, len) })
}

fn utf8_from_raw<'a>(ptr: *const u8, len: usize, label: &str) -> Result<&'a str, VerifyError> {
    let bytes = slice_from_raw(ptr, len)?;
    std::str::from_utf8(bytes)
        .map_err(|_| VerifyError::InvalidManifest(format!("{label} must be valid UTF-8")))
}

fn error_code(error: &VerifyError) -> &'static str {
    match error {
        VerifyError::LimitExceeded { .. } => "limitExceeded",
        VerifyError::InvalidKey(_) => "invalidKey",
        VerifyError::InvalidSignatureEnvelope(_) => "invalidSignatureEnvelope",
        VerifyError::ManifestDigestMismatch { .. } => "manifestDigestMismatch",
        VerifyError::SignatureVerificationFailed => "signatureVerificationFailed",
        VerifyError::InvalidManifest(_) => "invalidManifest",
        VerifyError::PolicyRejected(_) => "policyRejected",
        VerifyError::MissingFile(_) => "missingFile",
        VerifyError::FileIntegrityMismatch { .. } => "fileIntegrityMismatch",
        VerifyError::InvalidShaderAsset { .. } => "invalidShaderAsset",
        VerifyError::InvalidArchive(_) => "invalidArchive",
        VerifyError::Io(_) => "io",
    }
}

fn finish_json(result: Result<OutValue, VerifyError>) -> u32 {
    let (status, payload) = match result {
        Ok(OutValue::Object(mut obj)) => {
            obj.insert("ok".to_owned(), OutValue::Bool(true));
            (1u32, OutValue::Object(obj))
        }
        Ok(val) => (1u32, out_obj! { "ok": true, "value": val }),
        Err(error) => (
            0u32,
            out_obj! {
                "ok": false,
                "code": error_code(&error),
                "message": error.to_string(),
            },
        ),
    };
    let mut encoded = String::new();
    write_out_value(&payload, &mut encoded);
    STATE.with(|cell| {
        cell.borrow_mut().last_json = encoded.into_bytes();
    });
    status
}

fn parse_strict_json_value(bytes: &[u8], label: &str) -> Result<JsonValue, VerifyError> {
    parse_strict_json(bytes, false)
        .map_err(|msg| VerifyError::InvalidManifest(format!("{label}: {msg}")))
}

fn parse_pinned_keys_json(bytes: &[u8]) -> Result<Vec<PinnedKey>, VerifyError> {
    let root = parse_strict_json_value(bytes, "pinnedKeys")?;
    let arr = root
        .as_array()
        .ok_or_else(|| VerifyError::InvalidKey("pinnedKeys must be a JSON array".to_owned()))?;
    if arr.is_empty() || arr.len() > MAX_PINNED_KEYS {
        return Err(VerifyError::InvalidKey(format!(
            "pinnedKeys must contain between 1 and {MAX_PINNED_KEYS} keys"
        )));
    }
    let mut keys = Vec::with_capacity(arr.len());
    for item in arr {
        let obj = item
            .as_object()
            .ok_or_else(|| VerifyError::InvalidKey("each pinned key must be a JSON object".to_owned()))?;
        for field in obj.keys() {
            if !matches!(field.as_str(), "keyId" | "id" | "publicKey" | "ed25519Base64") {
                return Err(VerifyError::InvalidKey(format!(
                    "unexpected pinned key field `{field}`"
                )));
            }
        }
        let key_id = match (obj.get("keyId"), obj.get("id")) {
            (Some(_), Some(_)) => {
                return Err(VerifyError::InvalidKey(
                    "pinned key cannot specify both `keyId` and `id`".to_owned(),
                ));
            }
            (Some(JsonValue::Null), None) | (None, Some(JsonValue::Null)) | (None, None) => None,
            (Some(v), None) | (None, Some(v)) => {
                let s = v.as_str().ok_or_else(|| {
                    VerifyError::InvalidKey("pinned key id must be a string".to_owned())
                })?;
                if s.is_empty() {
                    return Err(VerifyError::InvalidKey(
                        "pinned key id must be non-empty".to_owned(),
                    ));
                }
                Some(s.to_owned())
            }
        };
        let pub_text = match (obj.get("publicKey"), obj.get("ed25519Base64")) {
            (Some(_), Some(_)) => {
                return Err(VerifyError::InvalidKey(
                    "pinned key cannot specify both `publicKey` and `ed25519Base64`".to_owned(),
                ));
            }
            (Some(v), None) | (None, Some(v)) => v.as_str().ok_or_else(|| {
                VerifyError::InvalidKey("pinned public key must be a string".to_owned())
            })?,
            (None, None) => {
                return Err(VerifyError::InvalidKey(
                    "pinned key requires `publicKey` or `ed25519Base64`".to_owned(),
                ));
            }
        };
        let public_key = PublicKey::parse_str(pub_text)?;
        keys.push(PinnedKey { key_id, public_key });
    }
    Ok(keys)
}

fn parse_size_policy_str(value: &str) -> Result<ManifestSizePolicy, VerifyError> {
    match value {
        "standalone" => Ok(ManifestSizePolicy::standalone()),
        "cloudDelivery" => Ok(ManifestSizePolicy::cloud_delivery()),
        other => Err(VerifyError::PolicyRejected(format!(
            "unsupported sizePolicy `{other}`"
        ))),
    }
}

fn parse_u64_field(obj: &JsonObject, name: &str) -> Result<Option<u64>, VerifyError> {
    match obj.get(name) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(v) => {
            let n = v.as_u64().ok_or_else(|| {
                VerifyError::PolicyRejected(format!("`{name}` must be a non-negative integer"))
            })?;
            if n > MAX_SAFE_JSON_INTEGER {
                return Err(VerifyError::PolicyRejected(format!(
                    "`{name}` exceeds max safe JSON integer"
                )));
            }
            Ok(Some(n))
        }
    }
}

fn parse_i64_field(obj: &JsonObject, name: &str) -> Result<Option<i64>, VerifyError> {
    match obj.get(name) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(v) => {
            let n = v.as_i64().ok_or_else(|| {
                VerifyError::PolicyRejected(format!("`{name}` must be an integer"))
            })?;
            Ok(Some(n))
        }
    }
}

fn parse_policy_json(bytes: &[u8]) -> Result<VerifyPolicy, VerifyError> {
    if bytes.is_empty() {
        return Ok(VerifyPolicy::default());
    }
    let root = parse_strict_json_value(bytes, "policy")?;
    let obj = root
        .as_object()
        .ok_or_else(|| VerifyError::PolicyRejected("policy must be a JSON object".to_owned()))?;
    for field in obj.keys() {
        if !matches!(
            field.as_str(),
            "expectedBundleId"
                | "bundleId"
                | "expectedHost"
                | "minimumVersion"
                | "nowUnixSecs"
                | "enforceExpiration"
                | "clockSkewSecs"
                | "supportedPlanFormat"
                | "supportedEngineApi"
                | "sizePolicy"
                | "allowedCapabilities"
                | "allowedWidgets"
        ) {
            return Err(VerifyError::PolicyRejected(format!(
                "unexpected policy field `{field}`"
            )));
        }
    }
    let expected_bundle_id = match (obj.get("expectedBundleId"), obj.get("bundleId")) {
        (Some(_), Some(_)) => {
            return Err(VerifyError::PolicyRejected(
                "policy cannot specify both `expectedBundleId` and `bundleId`".to_owned(),
            ));
        }
        (Some(JsonValue::Null), None) | (None, Some(JsonValue::Null)) | (None, None) => None,
        (Some(v), None) | (None, Some(v)) => {
            let s = v.as_str().ok_or_else(|| {
                VerifyError::PolicyRejected("`expectedBundleId` must be a string".to_owned())
            })?;
            if s.is_empty() {
                return Err(VerifyError::PolicyRejected(
                    "`expectedBundleId` must be non-empty".to_owned(),
                ));
            }
            Some(s.to_owned())
        }
    };
    let expected_host = match obj.get("expectedHost") {
        None | Some(JsonValue::Null) => None,
        Some(v) => {
            let s = v.as_str().ok_or_else(|| {
                VerifyError::PolicyRejected("`expectedHost` must be a string".to_owned())
            })?;
            if s.is_empty() {
                return Err(VerifyError::PolicyRejected(
                    "`expectedHost` must be non-empty".to_owned(),
                ));
            }
            Some(s.to_owned())
        }
    };
    let minimum_version = parse_u64_field(obj, "minimumVersion")?;
    if minimum_version == Some(0) {
        return Err(VerifyError::PolicyRejected(
            "`minimumVersion` must be >= 1".to_owned(),
        ));
    }
    let now_unix_secs = parse_i64_field(obj, "nowUnixSecs")?;
    let enforce_expiration = match obj.get("enforceExpiration") {
        None | Some(JsonValue::Null) => true,
        Some(v) => v.as_bool().ok_or_else(|| {
            VerifyError::PolicyRejected("`enforceExpiration` must be a boolean".to_owned())
        })?,
    };
    let clock_skew_secs = match parse_i64_field(obj, "clockSkewSecs")? {
        None => DEFAULT_CLOCK_SKEW_SECS,
        Some(n) if n >= 0 => n,
        Some(_) => {
            return Err(VerifyError::PolicyRejected(
                "`clockSkewSecs` must be >= 0".to_owned(),
            ));
        }
    };
    let supported_plan_format = match parse_u64_field(obj, "supportedPlanFormat")? {
        None => None,
        Some(n) => Some(u32::try_from(n).map_err(|_| {
            VerifyError::PolicyRejected("`supportedPlanFormat` out of u32 range".to_owned())
        })?),
    };
    let supported_engine_api = match parse_u64_field(obj, "supportedEngineApi")? {
        None => None,
        Some(n) => Some(u32::try_from(n).map_err(|_| {
            VerifyError::PolicyRejected("`supportedEngineApi` out of u32 range".to_owned())
        })?),
    };
    let size_policy = match obj.get("sizePolicy") {
        None | Some(JsonValue::Null) => None,
        Some(v) => {
            let s = v.as_str().ok_or_else(|| {
                VerifyError::PolicyRejected("`sizePolicy` must be a string".to_owned())
            })?;
            Some(parse_size_policy_str(s)?)
        }
    };
    let allowed_capabilities = match obj.get("allowedCapabilities") {
        None | Some(JsonValue::Null) => None,
        Some(v) => {
            let arr = v.as_array().ok_or_else(|| {
                VerifyError::PolicyRejected("`allowedCapabilities` must be an array".to_owned())
            })?;
            let mut caps = Vec::with_capacity(arr.len());
            for item in arr {
                let s = item.as_str().ok_or_else(|| {
                    VerifyError::PolicyRejected(
                        "`allowedCapabilities[]` entries must be strings".to_owned(),
                    )
                })?;
                caps.push(s.to_owned());
            }
            Some(caps)
        }
    };

    let allowed_widgets = match obj.get("allowedWidgets") {
        None | Some(JsonValue::Null) => None,
        Some(v) => {
            let arr = v.as_array().ok_or_else(|| {
                VerifyError::PolicyRejected("`allowedWidgets` must be an array".to_owned())
            })?;
            let mut widgets = Vec::with_capacity(arr.len());
            for item in arr {
                let s = item.as_str().ok_or_else(|| {
                    VerifyError::PolicyRejected(
                        "`allowedWidgets[]` entries must be strings".to_owned(),
                    )
                })?;
                widgets.push(s.to_owned());
            }
            Some(widgets)
        }
    };

    Ok(VerifyPolicy {
        expected_bundle_id,
        expected_host,
        minimum_version,
        now_unix_secs,
        enforce_expiration,
        clock_skew_secs,
        supported_plan_format,
        supported_engine_api,
        size_policy,
        allowed_capabilities,
        allowed_widgets,
    })
}

fn serialize_signature(sig: &VerifiedSignature) -> OutValue {
    out_obj! {
        "keyId": &sig.key_id,
        "manifestSha256": &sig.manifest_sha256,
        "signedAt": &sig.signed_at,
        "pinnedIndex": sig.pinned_index,
    }
}

fn serialize_manifest_file(file: &ManifestFile) -> OutValue {
    let mut obj = OutMap::new();
    obj.insert("key".to_owned(), OutValue::String(file.key.clone()));
    obj.insert("sha256".to_owned(), OutValue::String(file.sha256.clone()));
    obj.insert("sizeBytes".to_owned(), OutValue::U64(file.size_bytes));
    if let Some(ct) = &file.content_type {
        obj.insert("contentType".to_owned(), OutValue::String(ct.clone()));
    }
    OutValue::Object(obj)
}

fn serialize_manifest_asset(asset: &ManifestAsset) -> OutValue {
    out_obj! {
        "path": &asset.path,
        "kind": &asset.kind,
        "key": &asset.key,
        "sha256": &asset.sha256,
        "sizeBytes": asset.size_bytes,
        "contentType": &asset.content_type,
    }
}

fn serialize_locked_package(pkg: &ManifestLockedPackage) -> OutValue {
    let mut obj = OutMap::new();
    obj.insert("name".to_owned(), OutValue::String(pkg.name.clone()));
    obj.insert("version".to_owned(), OutValue::String(pkg.version.clone()));
    if let Some(host) = &pkg.host {
        obj.insert("host".to_owned(), OutValue::String(host.clone()));
    }
    obj.insert("sha256".to_owned(), OutValue::String(pkg.sha256.clone()));
    let deps: Vec<OutValue> = pkg
        .dependencies
        .iter()
        .map(|d| OutValue::String(d.clone()))
        .collect();
    obj.insert("dependencies".to_owned(), OutValue::Array(deps));
    OutValue::Object(obj)
}

fn serialize_exported_operation(op: &ManifestExportedOperation) -> OutValue {
    let mut obj = OutMap::new();
    obj.insert("name".to_owned(), OutValue::String(op.name.clone()));
    if let Some(desc) = &op.description {
        obj.insert("description".to_owned(), OutValue::String(desc.clone()));
    }
    obj.insert("mode".to_owned(), OutValue::String(op.mode.clone()));
    let caps: Vec<OutValue> = op
        .required_capabilities
        .iter()
        .map(|c| OutValue::String(c.clone()))
        .collect();
    obj.insert("requiredCapabilities".to_owned(), OutValue::Array(caps));
    obj.insert(
        "inputSchema".to_owned(),
        OutValue::RawJson(op.input_schema_json.clone()),
    );
    obj.insert(
        "outputSchema".to_owned(),
        OutValue::RawJson(op.output_schema_json.clone()),
    );
    obj.insert("entrypoint".to_owned(), OutValue::String(op.entrypoint.clone()));
    OutValue::Object(obj)
}

fn serialize_manifest(manifest: &ParsedManifest) -> OutValue {
    let assets: Vec<OutValue> = manifest.assets.iter().map(serialize_manifest_asset).collect();
    let web_dom_files: Vec<OutValue> = manifest
        .web_dom_files
        .iter()
        .map(serialize_manifest_file)
        .collect();
    let mut obj = OutMap::new();
    obj.insert("schema".to_owned(), OutValue::String(manifest.schema.clone()));
    if let Some(id) = &manifest.bundle_id {
        obj.insert("bundleId".to_owned(), OutValue::String(id.clone()));
    }
    if let Some(version) = manifest.version {
        obj.insert("version".to_owned(), OutValue::U64(version));
    }
    if let Some(mode) = &manifest.mode {
        obj.insert("mode".to_owned(), OutValue::String(mode.clone()));
    }
    if let Some(host) = &manifest.host {
        obj.insert("host".to_owned(), OutValue::String(host.clone()));
    }
    if let Some(created_at) = &manifest.created_at {
        obj.insert("createdAt".to_owned(), OutValue::String(created_at.clone()));
    }
    if let Some(expires_at) = &manifest.expires_at {
        obj.insert("expiresAt".to_owned(), OutValue::String(expires_at.clone()));
    }
    if let Some(min_plan_format) = manifest.min_plan_format {
        obj.insert(
            "minPlanFormat".to_owned(),
            OutValue::from(min_plan_format),
        );
    }
    if let Some(min_engine_api) = manifest.min_engine_api {
        obj.insert(
            "minEngineApi".to_owned(),
            OutValue::from(min_engine_api),
        );
    }
    if let Some(experience_id) = &manifest.experience_id {
        obj.insert(
            "experienceId".to_owned(),
            OutValue::String(experience_id.clone()),
        );
    }
    if let Some(experience_version_id) = &manifest.experience_version_id {
        obj.insert(
            "experienceVersionId".to_owned(),
            OutValue::String(experience_version_id.clone()),
        );
    }
    if let Some(app_id) = &manifest.app_id {
        obj.insert("appId".to_owned(), OutValue::String(app_id.clone()));
    }
    if let Some(app_platform_id) = &manifest.app_platform_id {
        obj.insert(
            "appPlatformId".to_owned(),
            OutValue::String(app_platform_id.clone()),
        );
    }
    if let Some(environment) = &manifest.environment {
        obj.insert(
            "environment".to_owned(),
            OutValue::String(environment.clone()),
        );
    }
    if let Some(build_id) = &manifest.build_id {
        obj.insert("buildId".to_owned(), OutValue::String(build_id.clone()));
    }
    if let Some(version_number) = manifest.version_number {
        obj.insert(
            "versionNumber".to_owned(),
            OutValue::U64(version_number),
        );
    }
    obj.insert("program".to_owned(), serialize_manifest_file(&manifest.program));
    obj.insert("assets".to_owned(), OutValue::Array(assets));
    obj.insert("webDomFiles".to_owned(), OutValue::Array(web_dom_files));
    if let Some(ops) = &manifest.operations {
        obj.insert("operations".to_owned(), serialize_manifest_file(ops));
    }
    if let Some(skill) = &manifest.generated_skill_md {
        obj.insert("generatedSkillMd".to_owned(), serialize_manifest_file(skill));
    }
    if !manifest.exported_operations.is_empty() {
        let ops: Vec<OutValue> = manifest
            .exported_operations
            .iter()
            .map(serialize_exported_operation)
            .collect();
        obj.insert("exportedOperations".to_owned(), OutValue::Array(ops));
    }
    if !manifest.required_capabilities.is_empty() {
        let caps: Vec<OutValue> = manifest
            .required_capabilities
            .iter()
            .map(|c| OutValue::String(c.clone()))
            .collect();
        obj.insert("requiredCapabilities".to_owned(), OutValue::Array(caps));
    }
    if !manifest.required_widgets.is_empty() {
        let widgets: Vec<OutValue> = manifest
            .required_widgets
            .iter()
            .map(|w| OutValue::String(w.clone()))
            .collect();
        obj.insert("requiredWidgets".to_owned(), OutValue::Array(widgets));
    }
    if !manifest.libraries.is_empty() {
        let libs: Vec<OutValue> = manifest
            .libraries
            .iter()
            .map(|l| OutValue::String(l.clone()))
            .collect();
        obj.insert("libraries".to_owned(), OutValue::Array(libs));
    }
    if !manifest.package_lock.is_empty() {
        let locked: Vec<OutValue> = manifest
            .package_lock
            .iter()
            .map(serialize_locked_package)
            .collect();
        obj.insert("packageLock".to_owned(), OutValue::Array(locked));
    }
    OutValue::Object(obj)
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len().saturating_mul(2));
    for &b in bytes {
        out.push(HEX[usize::from(b >> 4)] as char);
        out.push(HEX[usize::from(b & 0x0f)] as char);
    }
    out
}

#[unsafe(no_mangle)]
pub extern "C" fn nux_wasm_parse_public_key(key_ptr: *const u8, key_len: usize) -> u32 {
    finish_json((|| {
        let key_text = utf8_from_raw(key_ptr, key_len, "publicKey")?;
        let pk = PublicKey::parse_str(key_text)?;
        Ok(out_obj! {
            "nuxpub": pk.to_nuxpub_string(),
            "base64": pk.to_base64(),
            "hex": hex_encode(pk.as_bytes()),
            "defaultKeyId": pk.default_key_id(),
        })
    })())
}

#[unsafe(no_mangle)]
pub extern "C" fn nux_wasm_verify_ed25519_strict(
    key_ptr: *const u8,
    key_len: usize,
    msg_ptr: *const u8,
    msg_len: usize,
    sig_ptr: *const u8,
    sig_len: usize,
) -> u32 {
    finish_json((|| {
        let key_text = utf8_from_raw(key_ptr, key_len, "publicKey")?;
        let pk = PublicKey::parse_str(key_text)?;
        let msg = slice_from_raw(msg_ptr, msg_len)?;
        let sig_b64 = utf8_from_raw(sig_ptr, sig_len, "signature")?;
        let sig_bytes = decode_signature_base64_strict(sig_b64)?;
        verify_ed25519_strict(msg, &sig_bytes, &pk)?;
        Ok(out_obj! {})
    })())
}

#[unsafe(no_mangle)]
pub extern "C" fn nux_wasm_verify_manifest_signature(
    manifest_ptr: *const u8,
    manifest_len: usize,
    sig_ptr: *const u8,
    sig_len: usize,
    pins_ptr: *const u8,
    pins_len: usize,
) -> u32 {
    finish_json((|| {
        let manifest_bytes = slice_from_raw(manifest_ptr, manifest_len)?;
        let sig_bytes = slice_from_raw(sig_ptr, sig_len)?;
        let pins_bytes = slice_from_raw(pins_ptr, pins_len)?;
        let pins = parse_pinned_keys_json(pins_bytes)?;
        let verified = verify_manifest_signature(manifest_bytes, sig_bytes, &pins)?;
        Ok(out_obj! { "signature": serialize_signature(&verified) })
    })())
}

#[unsafe(no_mangle)]
pub extern "C" fn nux_wasm_verify_signed_manifest(
    manifest_ptr: *const u8,
    manifest_len: usize,
    sig_ptr: *const u8,
    sig_len: usize,
    pins_ptr: *const u8,
    pins_len: usize,
    policy_ptr: *const u8,
    policy_len: usize,
) -> u32 {
    finish_json((|| {
        let manifest_bytes = slice_from_raw(manifest_ptr, manifest_len)?;
        let sig_bytes = slice_from_raw(sig_ptr, sig_len)?;
        let pins_bytes = slice_from_raw(pins_ptr, pins_len)?;
        let policy_bytes = slice_from_raw(policy_ptr, policy_len)?;
        let pins = parse_pinned_keys_json(pins_bytes)?;
        let policy = parse_policy_json(policy_bytes)?;
        let verified = verify_signed_manifest(manifest_bytes, sig_bytes, &pins, &policy)?;
        Ok(out_obj! {
            "signature": serialize_signature(&verified.signature),
            "manifest": serialize_manifest(&verified.manifest),
        })
    })())
}

#[unsafe(no_mangle)]
pub extern "C" fn nux_wasm_parse_manifest(
    manifest_ptr: *const u8,
    manifest_len: usize,
    size_policy_ptr: *const u8,
    size_policy_len: usize,
) -> u32 {
    finish_json((|| {
        let manifest_bytes = slice_from_raw(manifest_ptr, manifest_len)?;
        let parsed = if size_policy_len == 0 {
            parse_manifest(manifest_bytes)?
        } else {
            let policy_name = utf8_from_raw(size_policy_ptr, size_policy_len, "sizePolicy")?;
            let size_policy = parse_size_policy_str(policy_name)?;
            parse_manifest_with_size_policy(manifest_bytes, size_policy)?
        };
        Ok(out_obj! { "manifest": serialize_manifest(&parsed) })
    })())
}

#[unsafe(no_mangle)]
pub extern "C" fn nux_wasm_verify_file_bytes(
    bytes_ptr: *const u8,
    bytes_len: usize,
    spec_ptr: *const u8,
    spec_len: usize,
) -> u32 {
    finish_json((|| {
        let bytes = slice_from_raw(bytes_ptr, bytes_len)?;
        let spec_bytes = slice_from_raw(spec_ptr, spec_len)?;
        let root = parse_strict_json_value(spec_bytes, "fileSpec")?;
        let obj = root
            .as_object()
            .ok_or_else(|| VerifyError::InvalidManifest("fileSpec must be an object".to_owned()))?;
        for field in obj.keys() {
            if !matches!(field.as_str(), "path" | "expectedSizeBytes" | "expectedSha256") {
                return Err(VerifyError::InvalidManifest(format!(
                    "unexpected fileSpec field `{field}`"
                )));
            }
        }
        let path = obj
            .get("path")
            .and_then(JsonValue::as_str)
            .ok_or_else(|| VerifyError::InvalidManifest("fileSpec missing `path`".to_owned()))?;
        let expected_sha256 = obj
            .get("expectedSha256")
            .and_then(JsonValue::as_str)
            .ok_or_else(|| {
                VerifyError::InvalidManifest("fileSpec missing `expectedSha256`".to_owned())
            })?;
        let expected_size = parse_u64_field(obj, "expectedSizeBytes")?.ok_or_else(|| {
            VerifyError::InvalidManifest("fileSpec missing `expectedSizeBytes`".to_owned())
        })?;
        verify_file_bytes(path, expected_sha256, expected_size, bytes)?;
        Ok(out_obj! {})
    })())
}

#[unsafe(no_mangle)]
pub extern "C" fn nux_wasm_verify_shader_bytes(
    bytes_ptr: *const u8,
    bytes_len: usize,
    spec_ptr: *const u8,
    spec_len: usize,
) -> u32 {
    finish_json((|| {
        let bytes = slice_from_raw(bytes_ptr, bytes_len)?;
        let spec_bytes = slice_from_raw(spec_ptr, spec_len)?;
        let root = parse_strict_json_value(spec_bytes, "shaderSpec")?;
        let obj = root.as_object().ok_or_else(|| {
            VerifyError::InvalidManifest("shaderSpec must be an object".to_owned())
        })?;
        for field in obj.keys() {
            if !matches!(
                field.as_str(),
                "path" | "kind" | "key" | "sha256" | "sizeBytes" | "contentType"
            ) {
                return Err(VerifyError::InvalidManifest(format!(
                    "unexpected shaderSpec field `{field}`"
                )));
            }
        }
        let req_str = |name: &str| -> Result<String, VerifyError> {
            obj.get(name)
                .and_then(JsonValue::as_str)
                .map(str::to_owned)
                .ok_or_else(|| VerifyError::InvalidManifest(format!("shaderSpec missing `{name}`")))
        };
        let asset = ManifestAsset {
            path: req_str("path")?,
            kind: req_str("kind")?,
            key: req_str("key")?,
            sha256: req_str("sha256")?,
            size_bytes: parse_u64_field(obj, "sizeBytes")?.ok_or_else(|| {
                VerifyError::InvalidManifest("shaderSpec missing `sizeBytes`".to_owned())
            })?,
            content_type: req_str("contentType")?,
        };
        verify_shader_bytes(&asset, bytes)?;
        Ok(out_obj! {})
    })())
}

#[unsafe(no_mangle)]
pub extern "C" fn nux_wasm_parse_rfc3339_utc_secs(ts_ptr: *const u8, ts_len: usize) -> u32 {
    finish_json((|| {
        let ts = utf8_from_raw(ts_ptr, ts_len, "timestamp")?;
        let secs = parse_rfc3339_utc_secs(ts).ok_or_else(|| {
            VerifyError::InvalidManifest(format!(
                "timestamp must be canonical 20-byte UTC YYYY-MM-DDTHH:MM:SSZ: `{ts}`"
            ))
        })?;
        Ok(out_obj! { "unixSecs": secs })
    })())
}

#[unsafe(no_mangle)]
pub extern "C" fn nux_wasm_validate_strict_json(
    bytes_ptr: *const u8,
    bytes_len: usize,
    check_safe_integers: u32,
) -> u32 {
    finish_json((|| {
        let bytes = slice_from_raw(bytes_ptr, bytes_len)?;
        validate_strict_json(bytes, check_safe_integers != 0)
            .map_err(VerifyError::InvalidManifest)?;
        Ok(out_obj! {})
    })())
}

#[unsafe(no_mangle)]
pub extern "C" fn nux_wasm_validate_relative_path(path_ptr: *const u8, path_len: usize) -> u32 {
    finish_json((|| {
        let path = utf8_from_raw(path_ptr, path_len, "path")?;
        validate_relative_path(path, "path")?;
        Ok(out_obj! {})
    })())
}

#[unsafe(no_mangle)]
pub extern "C" fn nux_wasm_sha256_hex(bytes_ptr: *const u8, bytes_len: usize) -> u32 {
    finish_json((|| {
        let bytes = slice_from_raw(bytes_ptr, bytes_len)?;
        Ok(out_obj! { "sha256": sha256_hex(bytes) })
    })())
}

#[unsafe(no_mangle)]
pub extern "C" fn nux_wasm_sha256_init() -> u32 {
    finish_json((|| {
        STATE.with(|cell| {
            let mut state = cell.borrow_mut();
            if state.hashers.len() >= MAX_OPEN_HASHERS {
                return Err(VerifyError::LimitExceeded {
                    what: "open sha256 hashers",
                    limit: MAX_OPEN_HASHERS as u64,
                    actual: state.hashers.len().saturating_add(1) as u64,
                });
            }
            let mut handle = state.next_hasher_handle;
            if handle == 0 {
                handle = 1;
            }
            while state.hashers.contains_key(&handle) {
                handle = handle.wrapping_add(1);
                if handle == 0 {
                    handle = 1;
                }
            }
            state.next_hasher_handle = handle.wrapping_add(1);
            if state.next_hasher_handle == 0 {
                state.next_hasher_handle = 1;
            }
            state.hashers.insert(
                handle,
                Sha256Stream {
                    hasher: Sha256::new(),
                    total_bytes: 0,
                },
            );
            Ok(out_obj! { "handle": handle })
        })
    })())
}

#[unsafe(no_mangle)]
pub extern "C" fn nux_wasm_sha256_update(
    handle: u32,
    chunk_ptr: *const u8,
    chunk_len: usize,
) -> u32 {
    finish_json((|| {
        let chunk = slice_from_raw(chunk_ptr, chunk_len)?;
        STATE.with(|cell| {
            let mut state = cell.borrow_mut();
            let stream = state
                .hashers
                .get_mut(&handle)
                .ok_or_else(|| VerifyError::Io("invalid sha256 stream handle".to_owned()))?;
            stream.hasher.update(chunk);
            stream.total_bytes = stream.total_bytes.saturating_add(chunk.len() as u64);
            Ok(out_obj! {})
        })
    })())
}

fn take_sha256_stream(handle: u32) -> Result<(String, u64), VerifyError> {
    STATE.with(|cell| {
        let stream = cell
            .borrow_mut()
            .hashers
            .remove(&handle)
            .ok_or_else(|| VerifyError::Io("invalid sha256 stream handle".to_owned()))?;
        let digest = stream.hasher.finalize();
        Ok((hex_encode(&digest), stream.total_bytes))
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn nux_wasm_sha256_finish(handle: u32) -> u32 {
    finish_json((|| {
        let (sha256, total_bytes) = take_sha256_stream(handle)?;
        Ok(out_obj! { "sha256": sha256, "sizeBytes": total_bytes })
    })())
}

#[unsafe(no_mangle)]
pub extern "C" fn nux_wasm_sha256_finish_verify_file(
    handle: u32,
    spec_ptr: *const u8,
    spec_len: usize,
) -> u32 {
    finish_json((|| {
        let (actual_sha256, actual_size) = take_sha256_stream(handle)?;
        let spec_bytes = slice_from_raw(spec_ptr, spec_len)?;
        let root = parse_strict_json_value(spec_bytes, "fileSpec")?;
        let obj = root
            .as_object()
            .ok_or_else(|| VerifyError::InvalidManifest("fileSpec must be an object".to_owned()))?;
        for field in obj.keys() {
            if !matches!(field.as_str(), "path" | "expectedSizeBytes" | "expectedSha256") {
                return Err(VerifyError::InvalidManifest(format!(
                    "unexpected fileSpec field `{field}`"
                )));
            }
        }
        let path = obj
            .get("path")
            .and_then(JsonValue::as_str)
            .ok_or_else(|| VerifyError::InvalidManifest("fileSpec missing `path`".to_owned()))?;
        let expected_sha256 = obj
            .get("expectedSha256")
            .and_then(JsonValue::as_str)
            .ok_or_else(|| {
                VerifyError::InvalidManifest("fileSpec missing `expectedSha256`".to_owned())
            })?;
        let expected_size = parse_u64_field(obj, "expectedSizeBytes")?.ok_or_else(|| {
            VerifyError::InvalidManifest("fileSpec missing `expectedSizeBytes`".to_owned())
        })?;
        if actual_size != expected_size {
            return Err(VerifyError::FileIntegrityMismatch {
                path: path.to_owned(),
                reason: format!("expected {expected_size} bytes, got {actual_size}"),
            });
        }
        if actual_sha256 != expected_sha256 {
            return Err(VerifyError::FileIntegrityMismatch {
                path: path.to_owned(),
                reason: format!("expected SHA-256 {expected_sha256}, got {actual_sha256}"),
            });
        }
        Ok(out_obj! {})
    })())
}

#[unsafe(no_mangle)]
pub extern "C" fn nux_wasm_sha256_finish_verify_shader(
    handle: u32,
    spec_ptr: *const u8,
    spec_len: usize,
) -> u32 {
    finish_json((|| {
        let (actual_sha256, actual_size) = take_sha256_stream(handle)?;
        let spec_bytes = slice_from_raw(spec_ptr, spec_len)?;
        let root = parse_strict_json_value(spec_bytes, "shaderSpec")?;
        let obj = root.as_object().ok_or_else(|| {
            VerifyError::InvalidManifest("shaderSpec must be an object".to_owned())
        })?;
        for field in obj.keys() {
            if !matches!(
                field.as_str(),
                "path" | "kind" | "key" | "sha256" | "sizeBytes" | "contentType"
            ) {
                return Err(VerifyError::InvalidManifest(format!(
                    "unexpected shaderSpec field `{field}`"
                )));
            }
        }
        let req_str = |name: &str| -> Result<String, VerifyError> {
            obj.get(name)
                .and_then(JsonValue::as_str)
                .map(str::to_owned)
                .ok_or_else(|| VerifyError::InvalidManifest(format!("shaderSpec missing `{name}`")))
        };
        let path = req_str("path")?;
        let kind = req_str("kind")?;
        let _key = req_str("key")?;
        let expected_sha256 = req_str("sha256")?;
        let content_type = req_str("contentType")?;
        let expected_size = parse_u64_field(obj, "sizeBytes")?.ok_or_else(|| {
            VerifyError::InvalidManifest("shaderSpec missing `sizeBytes`".to_owned())
        })?;
        if kind != "shader" {
            return Err(VerifyError::InvalidShaderAsset {
                path,
                reason: format!("expected asset kind `shader`, found `{kind}`"),
            });
        }
        if !content_type.eq_ignore_ascii_case("application/octet-stream") {
            return Err(VerifyError::InvalidShaderAsset {
                path,
                reason: format!(
                    "shader asset must use `application/octet-stream`, found `{content_type}`"
                ),
            });
        }
        if actual_size != expected_size {
            return Err(VerifyError::FileIntegrityMismatch {
                path,
                reason: format!("expected {expected_size} bytes, got {actual_size}"),
            });
        }
        if actual_sha256 != expected_sha256 {
            return Err(VerifyError::FileIntegrityMismatch {
                path,
                reason: format!("expected SHA-256 {expected_sha256}, got {actual_sha256}"),
            });
        }
        Ok(out_obj! {})
    })())
}

#[unsafe(no_mangle)]
pub extern "C" fn nux_wasm_sha256_abort(handle: u32) -> u32 {
    STATE.with(|cell| u32::from(cell.borrow_mut().hashers.remove(&handle).is_some()))
}

fn insert_archive(files: BTreeMap<String, Vec<u8>>) -> Result<(u32, Vec<String>), VerifyError> {
    STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        if state.archives.len() >= MAX_OPEN_ARCHIVES {
            return Err(VerifyError::LimitExceeded {
                what: "open archives",
                limit: MAX_OPEN_ARCHIVES as u64,
                actual: state.archives.len().saturating_add(1) as u64,
            });
        }
        let mut handle = state.next_handle;
        if handle == 0 {
            handle = 1;
        }
        while state.archives.contains_key(&handle) {
            handle = handle.wrapping_add(1);
            if handle == 0 {
                handle = 1;
            }
        }
        state.next_handle = handle.wrapping_add(1);
        if state.next_handle == 0 {
            state.next_handle = 1;
        }
        let keys: Vec<String> = files.keys().cloned().collect();
        state.archives.insert(handle, files);
        Ok((handle, keys))
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn nux_wasm_archive_verify_open(
    archive_ptr: *const u8,
    archive_len: usize,
    pins_ptr: *const u8,
    pins_len: usize,
    policy_ptr: *const u8,
    policy_len: usize,
) -> u32 {
    finish_json((|| {
        let archive_bytes = slice_from_raw(archive_ptr, archive_len)?;
        let pins_bytes = slice_from_raw(pins_ptr, pins_len)?;
        let policy_bytes = slice_from_raw(policy_ptr, policy_len)?;
        let pins = parse_pinned_keys_json(pins_bytes)?;
        let policy = parse_policy_json(policy_bytes)?;
        let verified = verify_and_extract_archive_bundle(archive_bytes, &pins, &policy)?;
        let (handle, entry_paths) = insert_archive(verified.files)?;
        Ok(out_obj! {
            "handle": handle,
            "signature": serialize_signature(&verified.signature),
            "manifest": serialize_manifest(&verified.manifest),
            "verifiedFiles": verified.verified_files,
            "entryPaths": entry_paths,
        })
    })())
}

#[unsafe(no_mangle)]
pub extern "C" fn nux_wasm_archive_open_unsigned(
    archive_ptr: *const u8,
    archive_len: usize,
    policy_ptr: *const u8,
    policy_len: usize,
) -> u32 {
    finish_json((|| {
        let archive_bytes = slice_from_raw(archive_ptr, archive_len)?;
        let policy_bytes = slice_from_raw(policy_ptr, policy_len)?;
        let policy = parse_policy_json(policy_bytes)?;
        let verified = verify_and_extract_unsigned_archive_bundle(archive_bytes, &policy)?;
        let (handle, entry_paths) = insert_archive(verified.files)?;
        Ok(out_obj! {
            "handle": handle,
            "manifest": serialize_manifest(&verified.manifest),
            "verifiedFiles": verified.verified_files,
            "entryPaths": entry_paths,
        })
    })())
}

#[unsafe(no_mangle)]
pub extern "C" fn nux_wasm_archive_read_entry(
    handle: u32,
    path_ptr: *const u8,
    path_len: usize,
) -> u32 {
    finish_json((|| {
        let path = utf8_from_raw(path_ptr, path_len, "entryPath")?;
        STATE.with(|cell| {
            let mut state = cell.borrow_mut();
            let bytes = state
                .archives
                .get(&handle)
                .and_then(|files| files.get(path))
                .cloned()
                .ok_or_else(|| VerifyError::MissingFile(path.to_owned()))?;
            let size = bytes.len();
            state.last_bin = bytes;
            Ok(out_obj! { "sizeBytes": size })
        })
    })())
}

#[unsafe(no_mangle)]
pub extern "C" fn nux_wasm_archive_close(handle: u32) -> u32 {
    STATE.with(|cell| {
        let removed = cell.borrow_mut().archives.remove(&handle).is_some();
        u32::from(removed)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_json_parses_signed_and_unsigned_fields_strictly() {
        let policy = parse_policy_json(
            br#"{
                "expectedBundleId": "com.example.app",
                "minimumVersion": 42,
                "nowUnixSecs": -100,
                "enforceExpiration": false,
                "clockSkewSecs": 0,
                "supportedPlanFormat": 7,
                "supportedEngineApi": 9,
                "sizePolicy": "cloudDelivery"
            }"#,
        );
        assert!(policy.is_ok(), "unexpected policy error: {policy:?}");
        if let Ok(p) = policy {
            assert_eq!(p.expected_bundle_id.as_deref(), Some("com.example.app"));
            assert_eq!(p.minimum_version, Some(42));
            assert_eq!(p.now_unix_secs, Some(-100));
            assert!(!p.enforce_expiration);
            assert_eq!(p.clock_skew_secs, 0);
            assert_eq!(p.supported_plan_format, Some(7));
            assert_eq!(p.supported_engine_api, Some(9));
            assert_eq!(p.size_policy, Some(ManifestSizePolicy::cloud_delivery()));
        }

        // `-0` is rejected as an integer, matching serde_json::Value::as_i64().
        assert!(parse_policy_json(br#"{"nowUnixSecs": -0}"#).is_err());
        // Duplicate keys are rejected by strict JSON parsing.
        assert!(parse_policy_json(br#"{"minimumVersion": 1, "minimumVersion": 2}"#).is_err());
    }

    #[test]
    fn finish_json_encodes_sorted_keys_and_escaped_strings() {
        let status = finish_json(Ok(out_obj! {
            "z": "quote\"slash\\nl\n",
            "a": -7i64,
            "items": vec!["x".to_owned(), "y".to_owned()],
        }));
        assert_eq!(status, 1);
        let raw = STATE.with(|cell| cell.borrow().last_json.clone());
        assert_eq!(
            String::from_utf8(raw).ok().as_deref(),
            Some(r#"{"a":-7,"items":["x","y"],"ok":true,"z":"quote\"slash\\nl\n"}"#)
        );

        let err_status = finish_json(Err(VerifyError::InvalidKey("bad \"key\"".to_owned())));
        assert_eq!(err_status, 0);
        let err_raw = STATE.with(|cell| cell.borrow().last_json.clone());
        assert_eq!(
            String::from_utf8(err_raw).ok().as_deref(),
            Some(r#"{"code":"invalidKey","message":"invalid Ed25519 key: bad \"key\"","ok":false}"#)
        );
    }
}
