//! Strict `manifest.json` parser, policy enforcement, and in-memory file /
//! shader integrity verification.
//!
//! Supports both the current `nuxie.nux-publication.v1` schema and the
//! standalone `nux.bundle.v2` schema, and enforces signature verification
//! **before** JSON parsing when invoked through [`verify_signed_manifest`].

use std::collections::{BTreeSet, HashMap};

use crate::VerifyError;
use crate::archive::{MAX_ARCHIVE_ENTRY_BYTES, MAX_ARCHIVE_TOTAL_BYTES};
use crate::crypto::{PinnedKey, is_lowercase_sha256_hex, sha256_hex};
use crate::json_strict::{JsonObject, JsonValue, MAX_SAFE_JSON_INTEGER, parse_strict_json};
use crate::signature::{VerifiedSignature, verify_manifest_signature};

/// Standalone bundle manifest schema (`nux.bundle.v2`).
pub const BUNDLE_MANIFEST_SCHEMA_V2: &str = "nux.bundle.v2";

/// Existing Nux publication manifest schema (`nuxie.nux-publication.v1`).
pub const LEGACY_PUBLICATION_SCHEMA_V1: &str = "nuxie.nux-publication.v1";

/// Maximum number of capability identifiers accepted in a single
/// `nux.bundle.v2` manifest `capabilities.requiredCapabilities` list
/// (aligned with `primer_compile::capabilities::MAX_REQUIRED_CAPABILITIES`).
pub const MAX_MANIFEST_CAPABILITIES: usize = 256;

/// Maximum byte length of a single capability identifier inside a manifest.
pub const MAX_MANIFEST_CAPABILITY_BYTES: usize = 128;

/// Maximum number of typed host widget tags accepted in a single
/// `nux.bundle.v2` manifest `capabilities.requiredWidgets` list.
pub const MAX_MANIFEST_WIDGETS: usize = 256;

/// Maximum byte length of a single widget tag inside `capabilities.requiredWidgets`.
pub const MAX_MANIFEST_WIDGET_BYTES: usize = 64;

/// Maximum number of library module paths accepted in `capabilities.libraries`.
pub const MAX_MANIFEST_LIBRARIES: usize = 1024;

/// Maximum byte length of a single library module path inside `capabilities.libraries`
/// (aligned with `primer_compile::limits::MAX_PATH_BYTES`).
pub const MAX_MANIFEST_LIBRARY_PATH_BYTES: usize = 1024;

/// Maximum number of locked packages accepted in `manifest.json`'s `packageLock[]`.
pub const MAX_MANIFEST_PACKAGE_LOCK: usize = 256;

/// Maximum number of direct dependencies accepted on one `packageLock[]` entry.
pub const MAX_MANIFEST_PACKAGE_DEPS: usize = 128;

/// Maximum number of exported operations accepted in `manifest.json`'s `exportedOperations[]`.
pub const MAX_MANIFEST_OPERATIONS: usize = 128;

/// Maximum byte length of an exported operation name in `manifest.json`.
pub const MAX_MANIFEST_OPERATION_NAME_BYTES: usize = 64;

/// Maximum byte length of an exported operation description in `manifest.json`.
pub const MAX_MANIFEST_OPERATION_DESC_BYTES: usize = 1024;

/// Maximum number of capabilities listed on a single `exportedOperations[]` entry.
pub const MAX_MANIFEST_OPERATION_CAPABILITIES: usize = 64;

/// Maximum canonical JSON byte length of an operation `inputSchema` or `outputSchema`.
pub const MAX_MANIFEST_OPERATION_SCHEMA_BYTES: usize = 65_536;

/// Maximum accepted byte length of `manifest.json` (`1 MiB`).
pub const MAX_MANIFEST_BYTES: usize = 1024 * 1024;

/// Maximum per-file byte size in standalone `.nux` bundles (`32 MiB`).
pub const MAX_STANDALONE_FILE_BYTES: u64 = MAX_ARCHIVE_ENTRY_BYTES as u64;

/// Maximum total declared byte size across a standalone `.nux` bundle (`128 MiB`).
pub const MAX_STANDALONE_TOTAL_BYTES: u64 = MAX_ARCHIVE_TOTAL_BYTES as u64;

/// Maximum per-media-blob byte size in Nuxie Cloud Delivery publications (`100 MiB`).
pub const MAX_CLOUD_MEDIA_BYTES: u64 = 100 * 1024 * 1024;

/// Default allowed clock skew when enforcing `expiresAt` (`300` seconds = 5 min).
pub const DEFAULT_CLOCK_SKEW_SECS: i64 = 300;

/// Schema-/policy-aware size limits enforced on declared manifest file entries
/// (`32 MiB`/file & `128 MiB` total for standalone `.nux` bundles; `100 MiB`
/// per media blob for Cloud Delivery).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ManifestSizePolicy {
    pub max_file_bytes: u64,
    pub max_media_bytes: u64,
    pub max_total_bytes: Option<u64>,
}

impl ManifestSizePolicy {
    /// Standalone `.nux` bundle limits (`32 MiB`/file, `128 MiB` total).
    pub const fn standalone() -> Self {
        Self {
            max_file_bytes: MAX_STANDALONE_FILE_BYTES,
            max_media_bytes: MAX_STANDALONE_FILE_BYTES,
            max_total_bytes: Some(MAX_STANDALONE_TOTAL_BYTES),
        }
    }

    /// Cloud Delivery publication limits (`32 MiB` non-media, `100 MiB` media).
    pub const fn cloud_delivery() -> Self {
        Self {
            max_file_bytes: MAX_STANDALONE_FILE_BYTES,
            max_media_bytes: MAX_CLOUD_MEDIA_BYTES,
            max_total_bytes: None,
        }
    }

    /// Returns the default size policy for a manifest schema string.
    pub fn for_schema(schema: &str) -> Self {
        if schema == LEGACY_PUBLICATION_SCHEMA_V1 {
            Self::cloud_delivery()
        } else {
            Self::standalone()
        }
    }

    /// Returns the per-asset size ceiling for `kind`.
    pub fn limit_for_asset_kind(&self, kind: &str) -> u64 {
        match kind {
            "video" | "audio" | "image" | "picture" | "model3d" => self.max_media_bytes,
            _ => self.max_file_bytes,
        }
    }
}

/// A content-addressed file reference inside a manifest (`plan.bin` or
/// `webDom` file).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestFile {
    pub key: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub content_type: Option<String>,
}

/// An asset entry inside `manifest.json`'s `assets` array.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestAsset {
    pub path: String,
    pub kind: String,
    pub key: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub content_type: String,
}

/// One content-addressed `[lib]` package recorded in `nux.bundle.v2`'s
/// `packageLock[]` array.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestLockedPackage {
    pub name: String,
    pub version: String,
    pub host: Option<String>,
    pub sha256: String,
    pub dependencies: Vec<String>,
}

/// One bounded exported operation descriptor recorded in `nux.bundle.v2`'s
/// `exportedOperations[]` array.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestExportedOperation {
    pub name: String,
    pub description: Option<String>,
    pub mode: String,
    pub required_capabilities: Vec<String>,
    pub input_schema_json: String,
    pub output_schema_json: String,
    pub entrypoint: String,
}

/// Parsed, strictly validated manifest (`nuxie.nux-publication.v1` or `nux.bundle.v2`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedManifest {
    pub schema: String,
    pub bundle_id: Option<String>,
    pub version: Option<u64>,
    pub mode: Option<String>,
    pub host: Option<String>,
    pub created_at: Option<String>,
    pub expires_at: Option<String>,
    pub min_plan_format: Option<u32>,
    pub min_engine_api: Option<u32>,
    pub experience_id: Option<String>,
    pub experience_version_id: Option<String>,
    pub app_id: Option<String>,
    pub app_platform_id: Option<String>,
    pub environment: Option<String>,
    pub build_id: Option<String>,
    pub version_number: Option<u64>,
    pub program: ManifestFile,
    pub assets: Vec<ManifestAsset>,
    pub web_dom_files: Vec<ManifestFile>,
    pub operations: Option<ManifestFile>,
    pub generated_skill_md: Option<ManifestFile>,
    pub exported_operations: Vec<ManifestExportedOperation>,
    pub required_capabilities: Vec<String>,
    pub required_widgets: Vec<String>,
    pub libraries: Vec<String>,
    pub package_lock: Vec<ManifestLockedPackage>,
}

/// Policy checks enforced after Ed25519 signature verification succeeds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyPolicy {
    pub expected_bundle_id: Option<String>,
    /// Optional expected host contract (for example `"nuxie/workspace@1"`);
    /// when `Some`, rejects manifests whose `host` is missing or differs.
    pub expected_host: Option<String>,
    pub minimum_version: Option<u64>,
    pub now_unix_secs: Option<i64>,
    pub enforce_expiration: bool,
    pub clock_skew_secs: i64,
    pub supported_plan_format: Option<u32>,
    pub supported_engine_api: Option<u32>,
    /// Optional size policy override; when `None`, uses
    /// [`ManifestSizePolicy::for_schema`].
    pub size_policy: Option<ManifestSizePolicy>,
    /// Optional allowlist of capabilities permitted by the host; when `Some`,
    /// any capability in `manifest.required_capabilities` outside this list is
    /// rejected fail-closed.
    pub allowed_capabilities: Option<Vec<String>>,
    /// Optional allowlist of typed host widget tags permitted by the host;
    /// when `Some`, any widget tag in `manifest.required_widgets` outside this
    /// list is rejected fail-closed.
    pub allowed_widgets: Option<Vec<String>>,
}

impl Default for VerifyPolicy {
    fn default() -> Self {
        Self {
            expected_bundle_id: None,
            expected_host: None,
            minimum_version: None,
            now_unix_secs: None,
            enforce_expiration: true,
            clock_skew_secs: DEFAULT_CLOCK_SKEW_SECS,
            supported_plan_format: None,
            supported_engine_api: None,
            size_policy: None,
            allowed_capabilities: None,
            allowed_widgets: None,
        }
    }
}

impl VerifyPolicy {
    /// Resolves the effective [`ManifestSizePolicy`] for `schema`.
    pub fn resolved_size_policy(&self, schema: &str) -> ManifestSizePolicy {
        self.size_policy.unwrap_or_else(|| ManifestSizePolicy::for_schema(schema))
    }
}

/// Output of [`verify_signed_manifest`]: cryptographically verified signature
/// metadata plus the strictly parsed, policy-checked manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedManifest {
    pub signature: VerifiedSignature,
    pub manifest: ParsedManifest,
}

/// Verifies `signature_json_bytes` against `manifest_bytes` **before** parsing
/// `manifest_bytes`, then parses `manifest.json` and enforces `policy`.
pub fn verify_signed_manifest(
    manifest_bytes: &[u8],
    signature_json_bytes: &[u8],
    pinned_keys: &[PinnedKey],
    policy: &VerifyPolicy,
) -> Result<VerifiedManifest, VerifyError> {
    let signature = verify_manifest_signature(manifest_bytes, signature_json_bytes, pinned_keys)?;
    let manifest = match policy.size_policy {
        Some(size_policy) => parse_manifest_with_size_policy(manifest_bytes, size_policy)?,
        None => parse_manifest(manifest_bytes)?,
    };
    enforce_policy(&manifest, policy)?;
    Ok(VerifiedManifest { signature, manifest })
}

/// Strictly parses `manifest.json` bytes (either `nuxie.nux-publication.v1` or
/// `nux.bundle.v2`) using the schema's default [`ManifestSizePolicy`].
pub fn parse_manifest(manifest_bytes: &[u8]) -> Result<ParsedManifest, VerifyError> {
    parse_manifest_inner(manifest_bytes, None)
}

/// Strictly parses `manifest.json` bytes enforcing an explicit
/// [`ManifestSizePolicy`].
pub fn parse_manifest_with_size_policy(
    manifest_bytes: &[u8],
    size_policy: ManifestSizePolicy,
) -> Result<ParsedManifest, VerifyError> {
    parse_manifest_inner(manifest_bytes, Some(size_policy))
}

fn parse_manifest_inner(
    manifest_bytes: &[u8],
    size_policy_override: Option<ManifestSizePolicy>,
) -> Result<ParsedManifest, VerifyError> {
    if manifest_bytes.is_empty() {
        return Err(VerifyError::InvalidManifest("manifest.json is empty".to_owned()));
    }
    if manifest_bytes.len() > MAX_MANIFEST_BYTES {
        return Err(VerifyError::LimitExceeded {
            what: "manifest.json",
            limit: MAX_MANIFEST_BYTES as u64,
            actual: manifest_bytes.len() as u64,
        });
    }
    let root = parse_strict_json(manifest_bytes, true).map_err(VerifyError::InvalidManifest)?;
    let obj = root
        .as_object()
        .ok_or_else(|| VerifyError::InvalidManifest("root must be a JSON object".to_owned()))?;
    let schema = obj
        .get("schema")
        .and_then(JsonValue::as_str)
        .ok_or_else(|| VerifyError::InvalidManifest("missing string `schema`".to_owned()))?;
    let size_policy = size_policy_override.unwrap_or_else(|| ManifestSizePolicy::for_schema(schema));

    let parsed = match schema {
        LEGACY_PUBLICATION_SCHEMA_V1 => parse_v1(obj, schema, size_policy)?,
        BUNDLE_MANIFEST_SCHEMA_V2 => parse_v2(obj, schema, size_policy)?,
        other => {
            return Err(VerifyError::InvalidManifest(format!(
                "unsupported manifest schema `{other}`"
            )));
        }
    };
    enforce_total_size_limit(&parsed, size_policy)?;
    Ok(parsed)
}

fn record_manifest_key<'a>(
    seen_keys: &mut HashMap<String, u32>,
    seen_meta: &mut Vec<(&'a str, u64)>,
    total: &mut u64,
    key: &'a str,
    sha256: &'a str,
    size_bytes: u64,
) -> Result<(), VerifyError> {
    if let Some(&slot) = seen_keys.get(key)
        && let Some(&(prev_sha, prev_size)) = seen_meta.get(slot as usize)
    {
        if prev_sha != sha256 || prev_size != size_bytes {
            return Err(VerifyError::InvalidManifest(format!(
                "conflicting manifest declarations for storage key `{key}`"
            )));
        }
        return Ok(());
    }
    let slot = seen_meta.len() as u32;
    seen_meta.push((sha256, size_bytes));
    seen_keys.insert(key.to_owned(), slot);
    *total = total.saturating_add(size_bytes);
    Ok(())
}

fn enforce_total_size_limit(
    manifest: &ParsedManifest,
    size_policy: ManifestSizePolicy,
) -> Result<(), VerifyError> {
    let mut seen_keys: HashMap<String, u32> = HashMap::new();
    let mut seen_meta: Vec<(&str, u64)> = Vec::new();
    let mut total: u64 = 0;

    record_manifest_key(
        &mut seen_keys,
        &mut seen_meta,
        &mut total,
        &manifest.program.key,
        &manifest.program.sha256,
        manifest.program.size_bytes,
    )?;
    for asset in &manifest.assets {
        record_manifest_key(
            &mut seen_keys,
            &mut seen_meta,
            &mut total,
            &asset.key,
            &asset.sha256,
            asset.size_bytes,
        )?;
    }
    for web_file in &manifest.web_dom_files {
        record_manifest_key(
            &mut seen_keys,
            &mut seen_meta,
            &mut total,
            &web_file.key,
            &web_file.sha256,
            web_file.size_bytes,
        )?;
    }
    if let Some(ops) = &manifest.operations {
        record_manifest_key(
            &mut seen_keys,
            &mut seen_meta,
            &mut total,
            &ops.key,
            &ops.sha256,
            ops.size_bytes,
        )?;
    }
    if let Some(skill) = &manifest.generated_skill_md {
        record_manifest_key(
            &mut seen_keys,
            &mut seen_meta,
            &mut total,
            &skill.key,
            &skill.sha256,
            skill.size_bytes,
        )?;
    }

    if let Some(max_total) = size_policy.max_total_bytes
        && total > max_total
    {
        return Err(VerifyError::LimitExceeded {
            what: "manifest total declared sizeBytes",
            limit: max_total,
            actual: total,
        });
    }
    Ok(())
}

fn required_non_empty_string_when_present(
    obj: &JsonObject,
    field: &str,
) -> Result<Option<String>, VerifyError> {
    match obj.get(field) {
        None => Ok(None),
        Some(JsonValue::String(s)) if !s.trim().is_empty() => Ok(Some(s.clone())),
        Some(_) => Err(VerifyError::InvalidManifest(format!(
            "`{field}` must be a non-empty string"
        ))),
    }
}

fn parse_v1(
    obj: &JsonObject,
    schema: &str,
    size_policy: ManifestSizePolicy,
) -> Result<ParsedManifest, VerifyError> {
    for key in obj.keys() {
        if !matches!(
            key.as_str(),
            "schema"
                | "plan"
                | "assets"
                | "experienceId"
                | "experienceVersionId"
                | "appId"
                | "appPlatformId"
                | "environment"
                | "buildId"
                | "versionNumber"
                | "webBundle"
        ) {
            return Err(VerifyError::InvalidManifest(format!(
                "unexpected v1 manifest field `{key}`"
            )));
        }
    }
    let program = parse_file_entry(
        obj.get("plan")
            .ok_or_else(|| VerifyError::InvalidManifest("missing `plan` entry".to_owned()))?,
        "plan",
        size_policy.max_file_bytes,
    )?;
    let assets = parse_assets(obj.get("assets"), size_policy)?;

    let has_any_identity = obj.contains_key("experienceId")
        || obj.contains_key("experienceVersionId")
        || obj.contains_key("appId")
        || obj.contains_key("appPlatformId")
        || obj.contains_key("environment")
        || obj.contains_key("buildId")
        || obj.contains_key("versionNumber")
        || obj.contains_key("webBundle");

    let experience_id = required_non_empty_string_when_present(obj, "experienceId")?;
    let experience_version_id = required_non_empty_string_when_present(obj, "experienceVersionId")?;
    let app_id = required_non_empty_string_when_present(obj, "appId")?;
    let app_platform_id = required_non_empty_string_when_present(obj, "appPlatformId")?;
    let environment = required_non_empty_string_when_present(obj, "environment")?;
    let build_id = required_non_empty_string_when_present(obj, "buildId")?;
    if let Some(env) = &environment
        && !matches!(env.as_str(), "live" | "test")
    {
        return Err(VerifyError::InvalidManifest(format!(
            "`environment` must be `live` or `test`, found `{env}`"
        )));
    }
    let version_number = match obj.get("versionNumber") {
        None => None,
        Some(value) => {
            let n = value.as_u64().ok_or_else(|| {
                VerifyError::InvalidManifest(
                    "`versionNumber` must be a positive integer in 1..=9007199254740991".to_owned(),
                )
            })?;
            if n == 0 || n > MAX_SAFE_JSON_INTEGER {
                return Err(VerifyError::InvalidManifest(format!(
                    "`versionNumber` must be in 1..={MAX_SAFE_JSON_INTEGER}, found {n}"
                )));
            }
            Some(n)
        }
    };

    if has_any_identity
        && (experience_id.is_none()
            || experience_version_id.is_none()
            || (app_id.is_none() && app_platform_id.is_none())
            || environment.is_none()
            || build_id.is_none())
    {
        return Err(VerifyError::InvalidManifest(
            "identity-bound v1 publication manifest must include `experienceId`, `experienceVersionId`, `appId` or `appPlatformId`, `environment`, and `buildId`".to_owned(),
        ));
    }

    let web_dom_files = match obj.get("webBundle") {
        None => Vec::new(),
        Some(value) => parse_v1_web_bundle_files(value, &program, &assets, size_policy)?,
    };

    Ok(ParsedManifest {
        schema: schema.to_owned(),
        bundle_id: None,
        version: None,
        mode: None,
        host: None,
        created_at: None,
        expires_at: None,
        min_plan_format: None,
        min_engine_api: None,
        experience_id,
        experience_version_id,
        app_id,
        app_platform_id,
        environment,
        build_id,
        version_number,
        program,
        assets,
        web_dom_files,
        operations: None,
        generated_skill_md: None,
        exported_operations: Vec::new(),
        required_capabilities: Vec::new(),
        required_widgets: Vec::new(),
        libraries: Vec::new(),
        package_lock: Vec::new(),
    })
}

fn parse_v1_web_bundle_files(
    value: &JsonValue,
    top_level_plan: &ManifestFile,
    top_level_assets: &[ManifestAsset],
    size_policy: ManifestSizePolicy,
) -> Result<Vec<ManifestFile>, VerifyError> {
    let wb = value
        .as_object()
        .ok_or_else(|| VerifyError::InvalidManifest("`webBundle` must be an object".to_owned()))?;
    let wb_schema = wb
        .get("schema")
        .and_then(JsonValue::as_str)
        .ok_or_else(|| {
            VerifyError::InvalidManifest("`webBundle` missing string `schema`".to_owned())
        })?;
    match wb_schema {
        "nuxie.nux-web-bundle.v1" => {
            for key in wb.keys() {
                if !matches!(
                    key.as_str(),
                    "schema"
                        | "moduleJs"
                        | "stylesCss"
                        | "manifestJson"
                        | "needsWasmIslands"
                        | "declaredEntryEvents"
                ) {
                    return Err(VerifyError::InvalidManifest(format!(
                        "unexpected `webBundle` field `{key}`"
                    )));
                }
            }
            let module_js = parse_file_entry(
                wb.get("moduleJs").ok_or_else(|| {
                    VerifyError::InvalidManifest("`webBundle` missing `moduleJs`".to_owned())
                })?,
                "webBundle.moduleJs",
                size_policy.max_file_bytes,
            )?;
            let styles_css = parse_file_entry(
                wb.get("stylesCss").ok_or_else(|| {
                    VerifyError::InvalidManifest("`webBundle` missing `stylesCss`".to_owned())
                })?,
                "webBundle.stylesCss",
                size_policy.max_file_bytes,
            )?;
            let manifest_json = parse_file_entry(
                wb.get("manifestJson").ok_or_else(|| {
                    VerifyError::InvalidManifest("`webBundle` missing `manifestJson`".to_owned())
                })?,
                "webBundle.manifestJson",
                size_policy.max_file_bytes,
            )?;
            if !wb.get("needsWasmIslands").is_some_and(JsonValue::is_boolean) {
                return Err(VerifyError::InvalidManifest(
                    "`webBundle.needsWasmIslands` must be a boolean".to_owned(),
                ));
            }
            if let Some(entries) = wb.get("declaredEntryEvents")
                && !entries.is_array()
            {
                return Err(VerifyError::InvalidManifest(
                    "`webBundle.declaredEntryEvents` must be an array".to_owned(),
                ));
            }
            Ok(vec![module_js, styles_css, manifest_json])
        }
        "nuxie.nux-web-wasm.v1" => {
            for key in wb.keys() {
                if !matches!(key.as_str(), "schema" | "plan" | "assets" | "reason") {
                    return Err(VerifyError::InvalidManifest(format!(
                        "unexpected `webBundle` field `{key}`"
                    )));
                }
            }
            let wb_plan = parse_file_entry(
                wb.get("plan").ok_or_else(|| {
                    VerifyError::InvalidManifest("`webBundle` missing `plan`".to_owned())
                })?,
                "webBundle.plan",
                size_policy.max_file_bytes,
            )?;
            if wb_plan != *top_level_plan {
                return Err(VerifyError::InvalidManifest(
                    "`webBundle.plan` must match the publication `plan`".to_owned(),
                ));
            }
            let wb_assets = parse_assets(wb.get("assets"), size_policy)?;
            if wb_assets != top_level_assets {
                return Err(VerifyError::InvalidManifest(
                    "`webBundle.assets` must match the publication `assets`".to_owned(),
                ));
            }
            match wb.get("reason").and_then(JsonValue::as_str) {
                Some(reason) if !reason.trim().is_empty() => {}
                _ => {
                    return Err(VerifyError::InvalidManifest(
                        "`webBundle.reason` must be a non-empty string".to_owned(),
                    ));
                }
            }
            Ok(Vec::new())
        }
        other => Err(VerifyError::InvalidManifest(format!(
            "unsupported `webBundle.schema` `{other}`"
        ))),
    }
}

fn parse_v2(
    obj: &JsonObject,
    schema: &str,
    size_policy: ManifestSizePolicy,
) -> Result<ParsedManifest, VerifyError> {
    for key in obj.keys() {
        if !matches!(
            key.as_str(),
            "schema"
                | "bundleId"
                | "version"
                | "mode"
                | "host"
                | "createdAt"
                | "expiresAt"
                | "exportedOperations"
                | "generatedSkillMd"
                | "minRuntime"
                | "compiler"
                | "operations"
                | "program"
                | "assets"
                | "webDom"
                | "capabilities"
                | "packageLock"
        ) {
            return Err(VerifyError::InvalidManifest(format!(
                "unexpected v2 manifest field `{key}`"
            )));
        }
    }
    let bundle_id = optional_non_empty_string(obj, "bundleId")?;
    let version = match obj.get("version") {
        None => None,
        Some(value) => {
            let n = value.as_u64().ok_or_else(|| {
                VerifyError::InvalidManifest(
                    "`version` must be a positive integer in 1..=9007199254740991".to_owned(),
                )
            })?;
            if n == 0 || n > MAX_SAFE_JSON_INTEGER {
                return Err(VerifyError::InvalidManifest(format!(
                    "`version` must be in 1..={MAX_SAFE_JSON_INTEGER}, found {n}"
                )));
            }
            Some(n)
        }
    };
    let mode = optional_non_empty_string(obj, "mode")?;
    if let Some(m) = &mode
        && !matches!(m.as_str(), "standalone" | "nuxie")
    {
        return Err(VerifyError::InvalidManifest(format!(
            "`mode` must be `standalone` or `nuxie`, found `{m}`"
        )));
    }
    let host = optional_non_empty_string(obj, "host")?;
    if let Some(h) = &host
        && !is_valid_manifest_host_contract(h)
    {
        return Err(VerifyError::InvalidManifest(format!(
            "invalid `host` contract `{h}`"
        )));
    }
    let created_at = optional_non_empty_string(obj, "createdAt")?;
    let expires_at = optional_non_empty_string(obj, "expiresAt")?;
    if let Some(ts) = &expires_at
        && parse_rfc3339_utc_secs(ts).is_none()
    {
        return Err(VerifyError::InvalidManifest(format!(
            "`expiresAt` must be canonical 20-byte UTC YYYY-MM-DDTHH:MM:SSZ: `{ts}`"
        )));
    }
    let (min_plan_format, min_engine_api) = match obj.get("minRuntime") {
        None | Some(JsonValue::Null) => (None, None),
        Some(value) => {
            let rt = value.as_object().ok_or_else(|| {
                VerifyError::InvalidManifest("`minRuntime` must be an object".to_owned())
            })?;
            let pf = match rt.get("planFormat") {
                None | Some(JsonValue::Null) => None,
                Some(v) => {
                    let n = v.as_u64().ok_or_else(|| {
                        VerifyError::InvalidManifest(
                            "`minRuntime.planFormat` must be a non-negative integer".to_owned(),
                        )
                    })?;
                    Some(u32::try_from(n).map_err(|_| {
                        VerifyError::InvalidManifest("`minRuntime.planFormat` out of range".to_owned())
                    })?)
                }
            };
            let ea = match rt.get("engineApi") {
                None | Some(JsonValue::Null) => None,
                Some(v) => {
                    let n = v.as_u64().ok_or_else(|| {
                        VerifyError::InvalidManifest(
                            "`minRuntime.engineApi` must be a non-negative integer".to_owned(),
                        )
                    })?;
                    Some(u32::try_from(n).map_err(|_| {
                        VerifyError::InvalidManifest("`minRuntime.engineApi` out of range".to_owned())
                    })?)
                }
            };
            (pf, ea)
        }
    };
    let program = parse_file_entry(
        obj.get("program")
            .ok_or_else(|| VerifyError::InvalidManifest("missing `program` entry".to_owned()))?,
        "program",
        size_policy.max_file_bytes,
    )?;
    let assets = parse_assets(obj.get("assets"), size_policy)?;
    let web_dom_files = match obj.get("webDom") {
        None | Some(JsonValue::Null) => Vec::new(),
        Some(value) => {
            let wd = value.as_object().ok_or_else(|| {
                VerifyError::InvalidManifest("`webDom` must be an object".to_owned())
            })?;
            let files = wd
                .get("files")
                .and_then(JsonValue::as_array)
                .ok_or_else(|| {
                    VerifyError::InvalidManifest("`webDom.files` must be an array".to_owned())
                })?;
            let mut parsed = Vec::with_capacity(files.len());
            for item in files {
                parsed.push(parse_file_entry(item, "webDom.files[]", size_policy.max_file_bytes)?);
            }
            parsed
        }
    };
    let (required_capabilities, required_widgets, libraries) = parse_v2_capabilities(obj.get("capabilities"))?;
    let package_lock = parse_v2_package_lock(obj.get("packageLock"), host.as_deref())?;
    let exported_operations =
        parse_v2_exported_operations(obj.get("exportedOperations"), &required_capabilities)?;
    let operations = match obj.get("operations") {
        None | Some(JsonValue::Null) => None,
        Some(value) => {
            let entry = parse_file_entry(value, "operations", size_policy.max_file_bytes)?;
            if entry.key != "operations.json" {
                return Err(VerifyError::InvalidManifest(format!(
                    "`operations.key` must be `operations.json`, found `{}`",
                    entry.key
                )));
            }
            Some(entry)
        }
    };
    let generated_skill_md = match obj.get("generatedSkillMd") {
        None | Some(JsonValue::Null) => None,
        Some(value) => {
            let entry = parse_file_entry(value, "generatedSkillMd", size_policy.max_file_bytes)?;
            if entry.key != "SKILL.md" {
                return Err(VerifyError::InvalidManifest(format!(
                    "`generatedSkillMd.key` must be `SKILL.md`, found `{}`",
                    entry.key
                )));
            }
            Some(entry)
        }
    };
    if !exported_operations.is_empty() && operations.is_none() {
        return Err(VerifyError::InvalidManifest(
            "`exportedOperations` requires a bound `operations` file entry".to_owned(),
        ));
    }
    Ok(ParsedManifest {
        schema: schema.to_owned(),
        bundle_id,
        version,
        mode,
        host,
        created_at,
        expires_at,
        min_plan_format,
        min_engine_api,
        experience_id: None,
        experience_version_id: None,
        app_id: None,
        app_platform_id: None,
        environment: None,
        build_id: None,
        version_number: None,
        program,
        assets,
        web_dom_files,
        operations,
        generated_skill_md,
        exported_operations,
        required_capabilities,
        required_widgets,
        libraries,
        package_lock,
    })
}

fn is_valid_manifest_operation_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    let Some(&first) = bytes.first() else {
        return false;
    };
    if bytes.len() > MAX_MANIFEST_OPERATION_NAME_BYTES || !first.is_ascii_lowercase() {
        return false;
    }
    bytes
        .iter()
        .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn parse_v2_exported_operations(
    value: Option<&JsonValue>,
    manifest_required_capabilities: &[String],
) -> Result<Vec<ManifestExportedOperation>, VerifyError> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    if matches!(value, JsonValue::Null) {
        return Ok(Vec::new());
    }
    let arr = value.as_array().ok_or_else(|| {
        VerifyError::InvalidManifest("`exportedOperations` must be an array".to_owned())
    })?;
    if arr.len() > MAX_MANIFEST_OPERATIONS {
        return Err(VerifyError::LimitExceeded {
            what: "exportedOperations",
            limit: MAX_MANIFEST_OPERATIONS as u64,
            actual: arr.len() as u64,
        });
    }
    let manifest_caps: BTreeSet<&str> = manifest_required_capabilities
        .iter()
        .map(String::as_str)
        .collect();
    let mut seen_names: BTreeSet<String> = BTreeSet::new();
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let obj = item.as_object().ok_or_else(|| {
            VerifyError::InvalidManifest("`exportedOperations[]` entries must be objects".to_owned())
        })?;
        for key in obj.keys() {
            if !matches!(
                key.as_str(),
                "name"
                    | "description"
                    | "mode"
                    | "requiredCapabilities"
                    | "inputSchema"
                    | "outputSchema"
                    | "entrypoint"
            ) {
                return Err(VerifyError::InvalidManifest(format!(
                    "unexpected `exportedOperations[]` field `{key}`"
                )));
            }
        }
        let name = obj
            .get("name")
            .and_then(JsonValue::as_str)
            .ok_or_else(|| {
                VerifyError::InvalidManifest("`exportedOperations[]` missing string `name`".to_owned())
            })?;
        if !is_valid_manifest_operation_name(name) {
            return Err(VerifyError::InvalidManifest(format!(
                "invalid operation name `{name}` in `exportedOperations`"
            )));
        }
        if !seen_names.insert(name.to_owned()) {
            return Err(VerifyError::InvalidManifest(format!(
                "duplicate operation `{name}` in `exportedOperations`"
            )));
        }
        let description = match obj.get("description") {
            None | Some(JsonValue::Null) => None,
            Some(JsonValue::String(s)) => {
                if s.len() > MAX_MANIFEST_OPERATION_DESC_BYTES {
                    return Err(VerifyError::LimitExceeded {
                        what: "exportedOperations[].description",
                        limit: MAX_MANIFEST_OPERATION_DESC_BYTES as u64,
                        actual: s.len() as u64,
                    });
                }
                Some(s.clone())
            }
            Some(_) => {
                return Err(VerifyError::InvalidManifest(format!(
                    "`exportedOperations` entry `{name}` `description` must be a string"
                )));
            }
        };
        let mode = obj
            .get("mode")
            .and_then(JsonValue::as_str)
            .ok_or_else(|| {
                VerifyError::InvalidManifest(format!(
                    "`exportedOperations` entry `{name}` missing string `mode`"
                ))
            })?;
        if !matches!(mode, "read" | "stage_draft") {
            return Err(VerifyError::InvalidManifest(format!(
                "`exportedOperations` entry `{name}` has invalid `mode` `{mode}`"
            )));
        }
        let expected_entrypoint = format!("ops/{name}");
        let entrypoint = obj
            .get("entrypoint")
            .and_then(JsonValue::as_str)
            .ok_or_else(|| {
                VerifyError::InvalidManifest(format!(
                    "`exportedOperations` entry `{name}` missing string `entrypoint`"
                ))
            })?;
        if entrypoint != expected_entrypoint {
            return Err(VerifyError::InvalidManifest(format!(
                "`exportedOperations` entry `{name}` `entrypoint` must be `{expected_entrypoint}`, found `{entrypoint}`"
            )));
        }
        let caps_arr = obj
            .get("requiredCapabilities")
            .and_then(JsonValue::as_array)
            .ok_or_else(|| {
                VerifyError::InvalidManifest(format!(
                    "`exportedOperations` entry `{name}` missing array `requiredCapabilities`"
                ))
            })?;
        if caps_arr.len() > MAX_MANIFEST_OPERATION_CAPABILITIES {
            return Err(VerifyError::LimitExceeded {
                what: "exportedOperations[].requiredCapabilities",
                limit: MAX_MANIFEST_OPERATION_CAPABILITIES as u64,
                actual: caps_arr.len() as u64,
            });
        }
        let mut seen_caps: BTreeSet<String> = BTreeSet::new();
        let mut required_capabilities = Vec::with_capacity(caps_arr.len());
        for cap_val in caps_arr {
            let cap = cap_val.as_str().ok_or_else(|| {
                VerifyError::InvalidManifest(format!(
                    "`exportedOperations` entry `{name}` `requiredCapabilities[]` must be strings"
                ))
            })?;
            if !is_valid_manifest_capability_id(cap) {
                return Err(VerifyError::InvalidManifest(format!(
                    "`exportedOperations` entry `{name}` has invalid capability `{cap}`"
                )));
            }
            if !seen_caps.insert(cap.to_owned()) {
                return Err(VerifyError::InvalidManifest(format!(
                    "`exportedOperations` entry `{name}` has duplicate capability `{cap}`"
                )));
            }
            if !manifest_caps.contains(cap) {
                return Err(VerifyError::InvalidManifest(format!(
                    "`exportedOperations` entry `{name}` requires capability `{cap}`, which is missing from manifest `capabilities.requiredCapabilities`"
                )));
            }
            required_capabilities.push(cap.to_owned());
        }
        let input_schema_val = obj.get("inputSchema").ok_or_else(|| {
            VerifyError::InvalidManifest(format!(
                "`exportedOperations` entry `{name}` missing object `inputSchema`"
            ))
        })?;
        let mut input_schema_nodes = 0usize;
        validate_operation_schema_value(input_schema_val, true, 0, &mut input_schema_nodes)
            .map_err(|msg| {
                VerifyError::InvalidManifest(format!(
                    "`exportedOperations` entry `{name}` invalid `inputSchema`: {msg}"
                ))
            })?;
        let input_schema_json = input_schema_val
            .to_canonical_json_bounded(MAX_MANIFEST_OPERATION_SCHEMA_BYTES)
            .map_err(|msg| {
                VerifyError::InvalidManifest(format!(
                    "`exportedOperations` entry `{name}` invalid `inputSchema`: {msg}"
                ))
            })?;

        let output_schema_val = obj.get("outputSchema").ok_or_else(|| {
            VerifyError::InvalidManifest(format!(
                "`exportedOperations` entry `{name}` missing object `outputSchema`"
            ))
        })?;
        let mut output_schema_nodes = 0usize;
        validate_operation_schema_value(output_schema_val, true, 0, &mut output_schema_nodes)
            .map_err(|msg| {
                VerifyError::InvalidManifest(format!(
                    "`exportedOperations` entry `{name}` invalid `outputSchema`: {msg}"
                ))
            })?;
        let output_schema_json = output_schema_val
            .to_canonical_json_bounded(MAX_MANIFEST_OPERATION_SCHEMA_BYTES)
            .map_err(|msg| {
                VerifyError::InvalidManifest(format!(
                    "`exportedOperations` entry `{name}` invalid `outputSchema`: {msg}"
                ))
            })?;

        out.push(ManifestExportedOperation {
            name: name.to_owned(),
            description,
            mode: mode.to_owned(),
            required_capabilities,
            input_schema_json,
            output_schema_json,
            entrypoint: entrypoint.to_owned(),
        });
    }
    Ok(out)
}

const MAX_OPERATION_SCHEMA_DEPTH: usize = 16;
const MAX_OPERATION_SCHEMA_NODES: usize = 2_048;
const MAX_OPERATIONS_DOC_STEPS: usize = 64;
const MAX_OPERATIONS_DOC_HOST_CALLS: usize = 16;
const MAX_OPERATIONS_DOC_DEPTH: usize = 16;
const MAX_OPERATIONS_DOC_EXPR_NODES: usize = 2_048;

fn is_forbidden_op_key(key: &str) -> bool {
    matches!(
        key,
        "__proto__"
            | "prototype"
            | "constructor"
            | "__defineGetter__"
            | "__defineSetter__"
            | "__lookupGetter__"
            | "__lookupSetter__"
            | "toString"
            | "valueOf"
            | "hasOwnProperty"
    )
}

fn is_valid_op_path(path: &str) -> bool {
    if path.is_empty() || path.len() > 256 {
        return false;
    }
    let mut segments = 0usize;
    for seg in path.split('.') {
        segments = segments.saturating_add(1);
        if segments > 16 || seg.is_empty() || seg.len() > 64 || is_forbidden_op_key(seg) {
            return false;
        }
        let bytes = seg.as_bytes();
        let all_digits = bytes.iter().all(u8::is_ascii_digit);
        let valid_ident = bytes
            .first()
            .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
            && bytes
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || *b == b'_');
        if !all_digits && !valid_ident {
            return false;
        }
    }
    true
}

fn is_valid_schema_type_str(t: &str) -> bool {
    matches!(
        t,
        "object" | "array" | "string" | "number" | "integer" | "boolean" | "null"
    )
}

fn is_finite_json_number(val: &JsonValue) -> bool {
    match val {
        JsonValue::U64(_) | JsonValue::I64(_) => true,
        JsonValue::NumberOther(raw) => raw.parse::<f64>().is_ok_and(f64::is_finite),
        _ => false,
    }
}

fn validate_operation_schema_value(
    val: &JsonValue,
    is_root: bool,
    depth: usize,
    nodes: &mut usize,
) -> Result<(), String> {
    if depth > MAX_OPERATION_SCHEMA_DEPTH {
        return Err(format!(
            "schema nesting exceeds maximum depth of {MAX_OPERATION_SCHEMA_DEPTH}"
        ));
    }
    *nodes = nodes.saturating_add(1);
    if *nodes > MAX_OPERATION_SCHEMA_NODES {
        return Err(format!(
            "schema exceeds maximum of {MAX_OPERATION_SCHEMA_NODES} nodes"
        ));
    }
    let obj = val
        .as_object()
        .ok_or_else(|| "schema must be a JSON object".to_owned())?;
    for key in obj.keys() {
        if is_forbidden_op_key(key) {
            return Err(format!("schema contains forbidden key `{key}`"));
        }
        if !matches!(
            key.as_str(),
            "type"
                | "properties"
                | "required"
                | "additionalProperties"
                | "items"
                | "enum"
                | "nullable"
                | "minLength"
                | "maxLength"
                | "minimum"
                | "maximum"
                | "minItems"
                | "maxItems"
                | "description"
                | "title"
        ) {
            return Err(format!("unsupported schema keyword `{key}`"));
        }
    }
    if is_root {
        if obj.get("type").and_then(JsonValue::as_str) != Some("object") {
            return Err("root schema `type` must be `\"object\"`".to_owned());
        }
    } else if let Some(ty) = obj.get("type") {
        match ty {
            JsonValue::String(s) => {
                if !is_valid_schema_type_str(s) {
                    return Err(format!("unsupported schema `type` `{s}`"));
                }
            }
            JsonValue::Array(arr) => {
                if arr.is_empty() || arr.len() > 7 {
                    return Err("schema `type` array must contain 1..=7 unique type strings".to_owned());
                }
                let mut seen: BTreeSet<&str> = BTreeSet::new();
                for entry in arr {
                    let s = entry
                        .as_str()
                        .ok_or_else(|| "schema `type` array entries must be strings".to_owned())?;
                    if !is_valid_schema_type_str(s) {
                        return Err(format!("unsupported schema `type` `{s}`"));
                    }
                    if !seen.insert(s) {
                        return Err(format!("duplicate schema `type` `{s}`"));
                    }
                }
            }
            _ => return Err("schema `type` must be a string or array of strings".to_owned()),
        }
    }
    if let Some(nullable) = obj.get("nullable")
        && nullable.as_bool().is_none()
    {
        return Err("schema `nullable` must be a boolean".to_owned());
    }
    if let Some(add_props) = obj.get("additionalProperties")
        && add_props.as_bool().is_none()
    {
        return Err("schema `additionalProperties` must be a boolean".to_owned());
    }
    let props_obj = match obj.get("properties") {
        None => None,
        Some(v) => {
            let props = v
                .as_object()
                .ok_or_else(|| "schema `properties` must be an object".to_owned())?;
            for (prop_name, prop_schema) in props.entries() {
                if prop_name.is_empty() || prop_name.len() > 128 {
                    return Err(format!(
                        "schema property name `{prop_name}` must be 1..=128 bytes"
                    ));
                }
                if is_forbidden_op_key(prop_name) {
                    return Err(format!(
                        "schema property `{prop_name}` uses a forbidden key name"
                    ));
                }
                validate_operation_schema_value(
                    prop_schema,
                    false,
                    depth.saturating_add(1),
                    nodes,
                )?;
            }
            Some(props)
        }
    };
    if let Some(req_val) = obj.get("required") {
        let reqs = req_val
            .as_array()
            .ok_or_else(|| "schema `required` must be an array of strings".to_owned())?;
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        for entry in reqs {
            let s = entry
                .as_str()
                .ok_or_else(|| "schema `required[]` entries must be strings".to_owned())?;
            if s.is_empty() || s.len() > 128 || is_forbidden_op_key(s) {
                return Err(format!("invalid `required` property name `{s}`"));
            }
            if !seen.insert(s) {
                return Err(format!("duplicate `required` property `{s}`"));
            }
            if let Some(props) = props_obj
                && !props.contains_key(s)
            {
                return Err(format!(
                    "`required` property `{s}` is not declared in `properties`"
                ));
            }
        }
    }
    if let Some(items_val) = obj.get("items") {
        validate_operation_schema_value(items_val, false, depth.saturating_add(1), nodes)?;
    }
    if let Some(enum_val) = obj.get("enum") {
        let vals = enum_val
            .as_array()
            .ok_or_else(|| "schema `enum` must be a non-empty array".to_owned())?;
        if vals.is_empty() || vals.len() > 256 {
            return Err("schema `enum` must contain 1..=256 values".to_owned());
        }
        for entry in vals {
            match entry {
                JsonValue::String(_)
                | JsonValue::Bool(_)
                | JsonValue::Null
                | JsonValue::U64(_)
                | JsonValue::I64(_) => {}
                JsonValue::NumberOther(raw) if raw.parse::<f64>().is_ok_and(f64::is_finite) => {}
                _ => {
                    return Err(
                        "schema `enum` entries must be scalar primitives or null".to_owned()
                    );
                }
            }
        }
    }
    for kw in ["minLength", "maxLength", "minItems", "maxItems"] {
        if let Some(v) = obj.get(kw)
            && v.as_u64().is_none()
        {
            return Err(format!("schema `{kw}` must be a non-negative integer"));
        }
    }
    for kw in ["minimum", "maximum"] {
        if let Some(v) = obj.get(kw)
            && !is_finite_json_number(v)
        {
            return Err(format!("schema `{kw}` must be a finite number"));
        }
    }
    for kw in ["description", "title"] {
        if let Some(v) = obj.get(kw)
            && v.as_str().is_none()
        {
            return Err(format!("schema `{kw}` must be a string"));
        }
    }
    Ok(())
}

/// Strictly validates an `operations.json` (`nux.operations.v1`) payload and
/// checks 1-to-1 consistency with the signed manifest's `exportedOperations[]`.
pub fn validate_operations_document(
    bytes: &[u8],
    expected_ops: &[ManifestExportedOperation],
) -> Result<(), VerifyError> {
    let parsed = parse_strict_json(bytes, false).map_err(|err| {
        VerifyError::InvalidManifest(format!("invalid `operations.json`: {err}"))
    })?;
    let root = parsed.as_object().ok_or_else(|| {
        VerifyError::InvalidManifest("`operations.json` root must be a JSON object".to_owned())
    })?;
    for key in root.keys() {
        if !matches!(key.as_str(), "format" | "descriptors" | "programs") {
            return Err(VerifyError::InvalidManifest(format!(
                "unexpected top-level field `{key}` in `operations.json`"
            )));
        }
    }
    let format = root
        .get("format")
        .and_then(JsonValue::as_str)
        .ok_or_else(|| {
            VerifyError::InvalidManifest("`operations.json` missing string `format`".to_owned())
        })?;
    if format != "nux.operations.v1" {
        return Err(VerifyError::InvalidManifest(format!(
            "`operations.json` `format` must be `nux.operations.v1`, found `{format}`"
        )));
    }

    let mut all_expected_caps: Vec<String> = Vec::new();
    let mut cap_set: BTreeSet<&str> = BTreeSet::new();
    for op in expected_ops {
        for cap in &op.required_capabilities {
            if cap_set.insert(cap.as_str()) {
                all_expected_caps.push(cap.clone());
            }
        }
    }
    let descriptors_val = root.get("descriptors").ok_or_else(|| {
        VerifyError::InvalidManifest("`operations.json` missing array `descriptors`".to_owned())
    })?;
    if descriptors_val.as_array().is_none() {
        return Err(VerifyError::InvalidManifest(
            "`operations.json` `descriptors` must be an array".to_owned(),
        ));
    }
    let doc_descriptors = parse_v2_exported_operations(Some(descriptors_val), &all_expected_caps)
        .map_err(|err| {
            VerifyError::InvalidManifest(format!(
                "`operations.json` invalid `descriptors`: {err}"
            ))
        })?;
    if doc_descriptors.len() != expected_ops.len() {
        return Err(VerifyError::InvalidManifest(format!(
            "`operations.json` declares {} descriptor(s), but manifest `exportedOperations` declares {}",
            doc_descriptors.len(),
            expected_ops.len()
        )));
    }
    let mut expected_by_name: HashMap<&str, &ManifestExportedOperation> =
        HashMap::with_capacity(expected_ops.len());
    for op in expected_ops {
        expected_by_name.insert(op.name.as_str(), op);
    }
    for desc in &doc_descriptors {
        let Some(manifest_op) = expected_by_name.get(desc.name.as_str()) else {
            return Err(VerifyError::InvalidManifest(format!(
                "`operations.json` descriptor `{}` is not declared in manifest `exportedOperations`",
                desc.name
            )));
        };
        if *manifest_op != desc {
            return Err(VerifyError::InvalidManifest(format!(
                "`operations.json` descriptor `{}` disagrees with manifest `exportedOperations`",
                desc.name
            )));
        }
    }

    let programs_obj = root
        .get("programs")
        .and_then(JsonValue::as_object)
        .ok_or_else(|| {
            VerifyError::InvalidManifest("`operations.json` missing object `programs`".to_owned())
        })?;
    if programs_obj.entries().len() != expected_ops.len() {
        return Err(VerifyError::InvalidManifest(format!(
            "`operations.json` declares {} program(s), but manifest `exportedOperations` declares {}",
            programs_obj.entries().len(),
            expected_ops.len()
        )));
    }
    let mut expected_entrypoints: BTreeSet<&str> = BTreeSet::new();
    for op in expected_ops {
        expected_entrypoints.insert(op.entrypoint.as_str());
    }
    for (ep, prog_val) in programs_obj.entries() {
        if !expected_entrypoints.contains(ep.as_str()) {
            return Err(VerifyError::InvalidManifest(format!(
                "`operations.json` program `{ep}` does not match any manifest `exportedOperations` entrypoint"
            )));
        }
        validate_operation_program_value(ep, prog_val)?;
    }
    Ok(())
}

fn validate_operation_program_value(
    expected_entrypoint: &str,
    val: &JsonValue,
) -> Result<(), VerifyError> {
    let obj = val.as_object().ok_or_else(|| {
        VerifyError::InvalidManifest(format!(
            "`operations.json` program `{expected_entrypoint}` must be an object"
        ))
    })?;
    for key in obj.keys() {
        if !matches!(key.as_str(), "version" | "entrypoint" | "steps") {
            return Err(VerifyError::InvalidManifest(format!(
                "`operations.json` program `{expected_entrypoint}` has unexpected field `{key}`"
            )));
        }
    }
    if obj.get("version").and_then(JsonValue::as_u64) != Some(1) {
        return Err(VerifyError::InvalidManifest(format!(
            "`operations.json` program `{expected_entrypoint}` `version` must be 1"
        )));
    }
    if obj.get("entrypoint").and_then(JsonValue::as_str) != Some(expected_entrypoint) {
        return Err(VerifyError::InvalidManifest(format!(
            "`operations.json` program `{expected_entrypoint}` `entrypoint` mismatch"
        )));
    }
    let steps = obj
        .get("steps")
        .and_then(JsonValue::as_array)
        .ok_or_else(|| {
            VerifyError::InvalidManifest(format!(
                "`operations.json` program `{expected_entrypoint}` missing array `steps`"
            ))
        })?;
    if steps.is_empty() {
        return Err(VerifyError::InvalidManifest(format!(
            "`operations.json` program `{expected_entrypoint}` `steps` must be non-empty"
        )));
    }
    let mut step_count = 0usize;
    let mut host_calls = 0usize;
    let mut expr_nodes = 0usize;
    validate_operation_steps_slice(
        expected_entrypoint,
        steps,
        &mut step_count,
        &mut host_calls,
        &mut expr_nodes,
        1,
    )
}

fn validate_operation_steps_slice(
    ep: &str,
    steps: &[JsonValue],
    step_count: &mut usize,
    host_calls: &mut usize,
    expr_nodes: &mut usize,
    depth: usize,
) -> Result<(), VerifyError> {
    if depth > MAX_OPERATIONS_DOC_DEPTH {
        return Err(VerifyError::InvalidManifest(format!(
            "`operations.json` program `{ep}` exceeds maximum step nesting depth {MAX_OPERATIONS_DOC_DEPTH}"
        )));
    }
    for step_val in steps {
        *step_count = step_count.saturating_add(1);
        if *step_count > MAX_OPERATIONS_DOC_STEPS {
            return Err(VerifyError::InvalidManifest(format!(
                "`operations.json` program `{ep}` exceeds maximum of {MAX_OPERATIONS_DOC_STEPS} steps"
            )));
        }
        let obj = step_val.as_object().ok_or_else(|| {
            VerifyError::InvalidManifest(format!(
                "`operations.json` program `{ep}` step must be an object"
            ))
        })?;
        let kind = obj
            .get("kind")
            .and_then(JsonValue::as_str)
            .ok_or_else(|| {
                VerifyError::InvalidManifest(format!(
                    "`operations.json` program `{ep}` step missing string `kind`"
                ))
            })?;
        match kind {
            "call" => {
                *host_calls = host_calls.saturating_add(1);
                if *host_calls > MAX_OPERATIONS_DOC_HOST_CALLS {
                    return Err(VerifyError::InvalidManifest(format!(
                        "`operations.json` program `{ep}` exceeds maximum of {MAX_OPERATIONS_DOC_HOST_CALLS} host calls"
                    )));
                }
                for key in obj.keys() {
                    if !matches!(
                        key.as_str(),
                        "kind" | "bind" | "library" | "name" | "callKind" | "args"
                    ) {
                        return Err(VerifyError::InvalidManifest(format!(
                            "`operations.json` program `{ep}` `call` step has unexpected field `{key}`"
                        )));
                    }
                }
                let bind = obj.get("bind").and_then(JsonValue::as_str).ok_or_else(|| {
                    VerifyError::InvalidManifest(format!(
                        "`operations.json` program `{ep}` `call` step missing string `bind`"
                    ))
                })?;
                if bind.is_empty() || bind.len() > 64 || is_forbidden_op_key(bind) {
                    return Err(VerifyError::InvalidManifest(format!(
                        "`operations.json` program `{ep}` invalid `bind` `{bind}`"
                    )));
                }
                let lib = obj
                    .get("library")
                    .and_then(JsonValue::as_str)
                    .ok_or_else(|| {
                        VerifyError::InvalidManifest(format!(
                            "`operations.json` program `{ep}` `call` step missing string `library`"
                        ))
                    })?;
                if lib.is_empty() || lib.len() > 128 {
                    return Err(VerifyError::InvalidManifest(format!(
                        "`operations.json` program `{ep}` invalid `library` `{lib}`"
                    )));
                }
                let name = obj.get("name").and_then(JsonValue::as_str).ok_or_else(|| {
                    VerifyError::InvalidManifest(format!(
                        "`operations.json` program `{ep}` `call` step missing string `name`"
                    ))
                })?;
                if name.is_empty() || name.len() > 64 || is_forbidden_op_key(name) {
                    return Err(VerifyError::InvalidManifest(format!(
                        "`operations.json` program `{ep}` invalid call `name` `{name}`"
                    )));
                }
                let call_kind = obj
                    .get("callKind")
                    .and_then(JsonValue::as_str)
                    .ok_or_else(|| {
                        VerifyError::InvalidManifest(format!(
                            "`operations.json` program `{ep}` `call` step missing `callKind`"
                        ))
                    })?;
                if !matches!(call_kind, "read" | "send") {
                    return Err(VerifyError::InvalidManifest(format!(
                        "`operations.json` program `{ep}` invalid `callKind` `{call_kind}`"
                    )));
                }
                let args = obj
                    .get("args")
                    .and_then(JsonValue::as_array)
                    .ok_or_else(|| {
                        VerifyError::InvalidManifest(format!(
                            "`operations.json` program `{ep}` `call` step missing array `args`"
                        ))
                    })?;
                if args.len() > 32 {
                    return Err(VerifyError::InvalidManifest(format!(
                        "`operations.json` program `{ep}` `call` step has more than 32 args"
                    )));
                }
                for arg in args {
                    validate_operation_expr_value(ep, arg, expr_nodes, 0)?;
                }
            }
            "let" => {
                for key in obj.keys() {
                    if !matches!(key.as_str(), "kind" | "bind" | "value") {
                        return Err(VerifyError::InvalidManifest(format!(
                            "`operations.json` program `{ep}` `let` step has unexpected field `{key}`"
                        )));
                    }
                }
                let bind = obj.get("bind").and_then(JsonValue::as_str).ok_or_else(|| {
                    VerifyError::InvalidManifest(format!(
                        "`operations.json` program `{ep}` `let` step missing string `bind`"
                    ))
                })?;
                if bind.is_empty() || bind.len() > 64 || is_forbidden_op_key(bind) {
                    return Err(VerifyError::InvalidManifest(format!(
                        "`operations.json` program `{ep}` invalid `let` bind `{bind}`"
                    )));
                }
                let val = obj.get("value").ok_or_else(|| {
                    VerifyError::InvalidManifest(format!(
                        "`operations.json` program `{ep}` `let` step missing `value`"
                    ))
                })?;
                validate_operation_expr_value(ep, val, expr_nodes, 0)?;
            }
            "if" => {
                for key in obj.keys() {
                    if !matches!(key.as_str(), "kind" | "cond" | "then" | "else") {
                        return Err(VerifyError::InvalidManifest(format!(
                            "`operations.json` program `{ep}` `if` step has unexpected field `{key}`"
                        )));
                    }
                }
                let cond = obj.get("cond").ok_or_else(|| {
                    VerifyError::InvalidManifest(format!(
                        "`operations.json` program `{ep}` `if` step missing `cond`"
                    ))
                })?;
                validate_operation_expr_value(ep, cond, expr_nodes, 0)?;
                let then_steps = obj
                    .get("then")
                    .and_then(JsonValue::as_array)
                    .ok_or_else(|| {
                        VerifyError::InvalidManifest(format!(
                            "`operations.json` program `{ep}` `if` step missing array `then`"
                        ))
                    })?;
                validate_operation_steps_slice(
                    ep,
                    then_steps,
                    step_count,
                    host_calls,
                    expr_nodes,
                    depth.saturating_add(1),
                )?;
                if let Some(else_val) = obj.get("else") {
                    let else_steps = else_val.as_array().ok_or_else(|| {
                        VerifyError::InvalidManifest(format!(
                            "`operations.json` program `{ep}` `if` step `else` must be an array"
                        ))
                    })?;
                    validate_operation_steps_slice(
                        ep,
                        else_steps,
                        step_count,
                        host_calls,
                        expr_nodes,
                        depth.saturating_add(1),
                    )?;
                }
            }
            "return" => {
                for key in obj.keys() {
                    if !matches!(key.as_str(), "kind" | "value") {
                        return Err(VerifyError::InvalidManifest(format!(
                            "`operations.json` program `{ep}` `return` step has unexpected field `{key}`"
                        )));
                    }
                }
                let val = obj.get("value").ok_or_else(|| {
                    VerifyError::InvalidManifest(format!(
                        "`operations.json` program `{ep}` `return` step missing `value`"
                    ))
                })?;
                validate_operation_expr_value(ep, val, expr_nodes, 0)?;
            }
            other => {
                return Err(VerifyError::InvalidManifest(format!(
                    "`operations.json` program `{ep}` has unknown step kind `{other}`"
                )));
            }
        }
    }
    Ok(())
}

fn validate_operation_expr_value(
    ep: &str,
    val: &JsonValue,
    expr_nodes: &mut usize,
    depth: usize,
) -> Result<(), VerifyError> {
    if depth > MAX_OPERATIONS_DOC_DEPTH {
        return Err(VerifyError::InvalidManifest(format!(
            "`operations.json` program `{ep}` expression exceeds max depth {MAX_OPERATIONS_DOC_DEPTH}"
        )));
    }
    *expr_nodes = expr_nodes.saturating_add(1);
    if *expr_nodes > MAX_OPERATIONS_DOC_EXPR_NODES {
        return Err(VerifyError::InvalidManifest(format!(
            "`operations.json` program `{ep}` exceeds max expression nodes {MAX_OPERATIONS_DOC_EXPR_NODES}"
        )));
    }
    match val {
        JsonValue::Null | JsonValue::Bool(_) | JsonValue::String(_) | JsonValue::U64(_) | JsonValue::I64(_) => {
            Ok(())
        }
        JsonValue::NumberOther(raw) => {
            if raw.parse::<f64>().is_ok_and(f64::is_finite) {
                Ok(())
            } else {
                Err(VerifyError::InvalidManifest(format!(
                    "`operations.json` program `{ep}` contains non-finite number literal"
                )))
            }
        }
        JsonValue::Array(_) => Err(VerifyError::InvalidManifest(format!(
            "`operations.json` program `{ep}` expressions must use `{{op:\"array\",items:[...]}}` instead of raw arrays"
        ))),
        JsonValue::Object(obj) => {
            let op = obj
                .get("op")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| {
                    VerifyError::InvalidManifest(format!(
                        "`operations.json` program `{ep}` expression object missing string `op`"
                    ))
                })?;
            let next = depth.saturating_add(1);
            match op {
                "input" | "item" => {
                    for key in obj.keys() {
                        if !matches!(key.as_str(), "op" | "path") {
                            return Err(VerifyError::InvalidManifest(format!(
                                "`operations.json` program `{ep}` `{op}` expr has unexpected field `{key}`"
                            )));
                        }
                    }
                    if let Some(path_val) = obj.get("path") {
                        let p = path_val.as_str().ok_or_else(|| {
                            VerifyError::InvalidManifest(format!(
                                "`operations.json` program `{ep}` `{op}.path` must be a string"
                            ))
                        })?;
                        if !is_valid_op_path(p) {
                            return Err(VerifyError::InvalidManifest(format!(
                                "`operations.json` program `{ep}` invalid `{op}.path` `{p}`"
                            )));
                        }
                    }
                    Ok(())
                }
                "var" => {
                    for key in obj.keys() {
                        if !matches!(key.as_str(), "op" | "name" | "path") {
                            return Err(VerifyError::InvalidManifest(format!(
                                "`operations.json` program `{ep}` `var` expr has unexpected field `{key}`"
                            )));
                        }
                    }
                    let name = obj.get("name").and_then(JsonValue::as_str).ok_or_else(|| {
                        VerifyError::InvalidManifest(format!(
                            "`operations.json` program `{ep}` `var` expr missing string `name`"
                        ))
                    })?;
                    if name.is_empty() || name.len() > 64 || is_forbidden_op_key(name) {
                        return Err(VerifyError::InvalidManifest(format!(
                            "`operations.json` program `{ep}` invalid `var.name` `{name}`"
                        )));
                    }
                    if let Some(path_val) = obj.get("path") {
                        let p = path_val.as_str().ok_or_else(|| {
                            VerifyError::InvalidManifest(format!(
                                "`operations.json` program `{ep}` `var.path` must be a string"
                            ))
                        })?;
                        if !is_valid_op_path(p) {
                            return Err(VerifyError::InvalidManifest(format!(
                                "`operations.json` program `{ep}` invalid `var.path` `{p}`"
                            )));
                        }
                    }
                    Ok(())
                }
                "coalesce" | "and" | "or" => {
                    for key in obj.keys() {
                        if !matches!(key.as_str(), "op" | "args") {
                            return Err(VerifyError::InvalidManifest(format!(
                                "`operations.json` program `{ep}` `{op}` expr has unexpected field `{key}`"
                            )));
                        }
                    }
                    let args = obj.get("args").and_then(JsonValue::as_array).ok_or_else(|| {
                        VerifyError::InvalidManifest(format!(
                            "`operations.json` program `{ep}` `{op}` expr missing array `args`"
                        ))
                    })?;
                    if args.is_empty() || args.len() > 32 {
                        return Err(VerifyError::InvalidManifest(format!(
                            "`operations.json` program `{ep}` `{op}.args` must contain 1..=32 items"
                        )));
                    }
                    for arg in args {
                        validate_operation_expr_value(ep, arg, expr_nodes, next)?;
                    }
                    Ok(())
                }
                "if" => {
                    for key in obj.keys() {
                        if !matches!(key.as_str(), "op" | "cond" | "then" | "else") {
                            return Err(VerifyError::InvalidManifest(format!(
                                "`operations.json` program `{ep}` `if` expr has unexpected field `{key}`"
                            )));
                        }
                    }
                    for field in ["cond", "then", "else"] {
                        let v = obj.get(field).ok_or_else(|| {
                            VerifyError::InvalidManifest(format!(
                                "`operations.json` program `{ep}` `if` expr missing `{field}`"
                            ))
                        })?;
                        validate_operation_expr_value(ep, v, expr_nodes, next)?;
                    }
                    Ok(())
                }
                "eq" | "neq" | "gt" | "gte" | "lt" | "lte" | "add" | "sub" | "mul" | "div" => {
                    for key in obj.keys() {
                        if !matches!(key.as_str(), "op" | "left" | "right") {
                            return Err(VerifyError::InvalidManifest(format!(
                                "`operations.json` program `{ep}` `{op}` expr has unexpected field `{key}`"
                            )));
                        }
                    }
                    for field in ["left", "right"] {
                        let v = obj.get(field).ok_or_else(|| {
                            VerifyError::InvalidManifest(format!(
                                "`operations.json` program `{ep}` `{op}` expr missing `{field}`"
                            ))
                        })?;
                        validate_operation_expr_value(ep, v, expr_nodes, next)?;
                    }
                    Ok(())
                }
                "not" | "len" => {
                    for key in obj.keys() {
                        if !matches!(key.as_str(), "op" | "arg") {
                            return Err(VerifyError::InvalidManifest(format!(
                                "`operations.json` program `{ep}` `{op}` expr has unexpected field `{key}`"
                            )));
                        }
                    }
                    let arg = obj.get("arg").ok_or_else(|| {
                        VerifyError::InvalidManifest(format!(
                            "`operations.json` program `{ep}` `{op}` expr missing `arg`"
                        ))
                    })?;
                    validate_operation_expr_value(ep, arg, expr_nodes, next)
                }
                "round" => {
                    for key in obj.keys() {
                        if !matches!(key.as_str(), "op" | "arg" | "digits") {
                            return Err(VerifyError::InvalidManifest(format!(
                                "`operations.json` program `{ep}` `round` expr has unexpected field `{key}`"
                            )));
                        }
                    }
                    let arg = obj.get("arg").ok_or_else(|| {
                        VerifyError::InvalidManifest(format!(
                            "`operations.json` program `{ep}` `round` expr missing `arg`"
                        ))
                    })?;
                    if let Some(d_val) = obj.get("digits") {
                        let d = d_val.as_u64().ok_or_else(|| {
                            VerifyError::InvalidManifest(format!(
                                "`operations.json` program `{ep}` `round.digits` must be an integer 0..=8"
                            ))
                        })?;
                        if d > 8 {
                            return Err(VerifyError::InvalidManifest(format!(
                                "`operations.json` program `{ep}` `round.digits` must be 0..=8"
                            )));
                        }
                    }
                    validate_operation_expr_value(ep, arg, expr_nodes, next)
                }
                "sum" => {
                    for key in obj.keys() {
                        if !matches!(key.as_str(), "op" | "items" | "field") {
                            return Err(VerifyError::InvalidManifest(format!(
                                "`operations.json` program `{ep}` `sum` expr has unexpected field `{key}`"
                            )));
                        }
                    }
                    let items = obj.get("items").ok_or_else(|| {
                        VerifyError::InvalidManifest(format!(
                            "`operations.json` program `{ep}` `sum` expr missing `items`"
                        ))
                    })?;
                    if let Some(f) = obj.get("field") {
                        let s = f.as_str().ok_or_else(|| {
                            VerifyError::InvalidManifest(format!(
                                "`operations.json` program `{ep}` `sum.field` must be a string"
                            ))
                        })?;
                        if !is_valid_op_path(s) {
                            return Err(VerifyError::InvalidManifest(format!(
                                "`operations.json` program `{ep}` invalid `sum.field` `{s}`"
                            )));
                        }
                    }
                    validate_operation_expr_value(ep, items, expr_nodes, next)
                }
                "count_where" => {
                    for key in obj.keys() {
                        if !matches!(key.as_str(), "op" | "items" | "field" | "equals") {
                            return Err(VerifyError::InvalidManifest(format!(
                                "`operations.json` program `{ep}` `count_where` expr has unexpected field `{key}`"
                            )));
                        }
                    }
                    let items = obj.get("items").ok_or_else(|| {
                        VerifyError::InvalidManifest(format!(
                            "`operations.json` program `{ep}` `count_where` missing `items`"
                        ))
                    })?;
                    let field = obj.get("field").and_then(JsonValue::as_str).ok_or_else(|| {
                        VerifyError::InvalidManifest(format!(
                            "`operations.json` program `{ep}` `count_where` missing string `field`"
                        ))
                    })?;
                    if !is_valid_op_path(field) {
                        return Err(VerifyError::InvalidManifest(format!(
                            "`operations.json` program `{ep}` invalid `count_where.field` `{field}`"
                        )));
                    }
                    let equals = obj.get("equals").ok_or_else(|| {
                        VerifyError::InvalidManifest(format!(
                            "`operations.json` program `{ep}` `count_where` missing `equals`"
                        ))
                    })?;
                    validate_operation_expr_value(ep, items, expr_nodes, next)?;
                    validate_operation_expr_value(ep, equals, expr_nodes, next)
                }
                "filter" => {
                    for key in obj.keys() {
                        if !matches!(key.as_str(), "op" | "items" | "where") {
                            return Err(VerifyError::InvalidManifest(format!(
                                "`operations.json` program `{ep}` `filter` expr has unexpected field `{key}`"
                            )));
                        }
                    }
                    let items = obj.get("items").ok_or_else(|| {
                        VerifyError::InvalidManifest(format!(
                            "`operations.json` program `{ep}` `filter` missing `items`"
                        ))
                    })?;
                    let where_expr = obj.get("where").ok_or_else(|| {
                        VerifyError::InvalidManifest(format!(
                            "`operations.json` program `{ep}` `filter` missing `where`"
                        ))
                    })?;
                    validate_operation_expr_value(ep, items, expr_nodes, next)?;
                    validate_operation_expr_value(ep, where_expr, expr_nodes, next)
                }
                "project" => {
                    for key in obj.keys() {
                        if !matches!(key.as_str(), "op" | "items" | "fields") {
                            return Err(VerifyError::InvalidManifest(format!(
                                "`operations.json` program `{ep}` `project` expr has unexpected field `{key}`"
                            )));
                        }
                    }
                    let items = obj.get("items").ok_or_else(|| {
                        VerifyError::InvalidManifest(format!(
                            "`operations.json` program `{ep}` `project` missing `items`"
                        ))
                    })?;
                    let fields = obj
                        .get("fields")
                        .and_then(JsonValue::as_object)
                        .ok_or_else(|| {
                            VerifyError::InvalidManifest(format!(
                                "`operations.json` program `{ep}` `project` missing object `fields`"
                            ))
                        })?;
                    validate_operation_expr_value(ep, items, expr_nodes, next)?;
                    for (k, v) in fields.entries() {
                        if k.is_empty() || k.len() > 128 || is_forbidden_op_key(k) {
                            return Err(VerifyError::InvalidManifest(format!(
                                "`operations.json` program `{ep}` invalid `project.fields` key `{k}`"
                            )));
                        }
                        validate_operation_expr_value(ep, v, expr_nodes, next)?;
                    }
                    Ok(())
                }
                "sort_by" => {
                    for key in obj.keys() {
                        if !matches!(key.as_str(), "op" | "items" | "field" | "dir") {
                            return Err(VerifyError::InvalidManifest(format!(
                                "`operations.json` program `{ep}` `sort_by` expr has unexpected field `{key}`"
                            )));
                        }
                    }
                    let items = obj.get("items").ok_or_else(|| {
                        VerifyError::InvalidManifest(format!(
                            "`operations.json` program `{ep}` `sort_by` missing `items`"
                        ))
                    })?;
                    let field = obj.get("field").and_then(JsonValue::as_str).ok_or_else(|| {
                        VerifyError::InvalidManifest(format!(
                            "`operations.json` program `{ep}` `sort_by` missing string `field`"
                        ))
                    })?;
                    if !is_valid_op_path(field) {
                        return Err(VerifyError::InvalidManifest(format!(
                            "`operations.json` program `{ep}` invalid `sort_by.field` `{field}`"
                        )));
                    }
                    if let Some(dir_val) = obj.get("dir") {
                        let d = dir_val.as_str().ok_or_else(|| {
                            VerifyError::InvalidManifest(format!(
                                "`operations.json` program `{ep}` `sort_by.dir` must be `asc` or `desc`"
                            ))
                        })?;
                        if !matches!(d, "asc" | "desc") {
                            return Err(VerifyError::InvalidManifest(format!(
                                "`operations.json` program `{ep}` invalid `sort_by.dir` `{d}`"
                            )));
                        }
                    }
                    validate_operation_expr_value(ep, items, expr_nodes, next)
                }
                "array" => {
                    for key in obj.keys() {
                        if !matches!(key.as_str(), "op" | "items") {
                            return Err(VerifyError::InvalidManifest(format!(
                                "`operations.json` program `{ep}` `array` expr has unexpected field `{key}`"
                            )));
                        }
                    }
                    let items = obj
                        .get("items")
                        .and_then(JsonValue::as_array)
                        .ok_or_else(|| {
                            VerifyError::InvalidManifest(format!(
                                "`operations.json` program `{ep}` `array` missing array `items`"
                            ))
                        })?;
                    if items.len() > 128 {
                        return Err(VerifyError::InvalidManifest(format!(
                            "`operations.json` program `{ep}` `array` exceeds 128 items"
                        )));
                    }
                    for item in items {
                        validate_operation_expr_value(ep, item, expr_nodes, next)?;
                    }
                    Ok(())
                }
                "object" => {
                    for key in obj.keys() {
                        if !matches!(key.as_str(), "op" | "fields") {
                            return Err(VerifyError::InvalidManifest(format!(
                                "`operations.json` program `{ep}` `object` expr has unexpected field `{key}`"
                            )));
                        }
                    }
                    let fields = obj
                        .get("fields")
                        .and_then(JsonValue::as_object)
                        .ok_or_else(|| {
                            VerifyError::InvalidManifest(format!(
                                "`operations.json` program `{ep}` `object` missing object `fields`"
                            ))
                        })?;
                    for (k, v) in fields.entries() {
                        if k.is_empty() || k.len() > 128 || is_forbidden_op_key(k) {
                            return Err(VerifyError::InvalidManifest(format!(
                                "`operations.json` program `{ep}` invalid `object.fields` key `{k}`"
                            )));
                        }
                        validate_operation_expr_value(ep, v, expr_nodes, next)?;
                    }
                    Ok(())
                }
                other => Err(VerifyError::InvalidManifest(format!(
                    "`operations.json` program `{ep}` has unknown expression op `{other}`"
                ))),
            }
        }
    }
}

fn is_valid_manifest_host_contract(host: &str) -> bool {
    if host.is_empty() || host.len() > 128 {
        return false;
    }
    let Some((path, version)) = host.split_once('@') else {
        return false;
    };
    if version.is_empty()
        || version.len() > 10
        || version.starts_with('0')
        || !version.bytes().all(|b| b.is_ascii_digit())
    {
        return false;
    }
    let Some((ns, contract)) = path.split_once('/') else {
        return false;
    };
    if contract.contains('/') {
        return false;
    }
    let is_slug = |seg: &str| {
        !seg.is_empty()
            && seg.len() <= 64
            && seg.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
            && !seg.ends_with('-')
            && !seg.ends_with('_')
            && seg
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
    };
    is_slug(ns) && is_slug(contract)
}

fn is_valid_manifest_package_name(name: &str) -> bool {
    if name.is_empty()
        || name.len() > 128
        || matches!(name, "nux" | "nuxie")
        || name.starts_with("nux/")
        || name.starts_with("nuxie/")
    {
        return false;
    }
    let valid_seg = |seg: &str| {
        !seg.is_empty()
            && seg.len() <= 64
            && seg != "."
            && seg != ".."
            && seg
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
    };
    match name.split_once('/') {
        None => valid_seg(name),
        Some((scope, pkg)) => !pkg.contains('/') && valid_seg(scope) && valid_seg(pkg),
    }
}

fn is_valid_strict_semver(raw: &str) -> bool {
    if raw.is_empty() || raw.len() > 128 {
        return false;
    }
    let (without_build, build) = match raw.split_once('+') {
        Some((before, after)) => (before, Some(after)),
        None => (raw, None),
    };
    if let Some(build) = build {
        if build.is_empty()
            || !build.split('.').all(|id| {
                !id.is_empty()
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
        {
            return false;
        }
    }
    let (core, pre) = match without_build.split_once('-') {
        Some((before, after)) => (before, Some(after)),
        None => (without_build, None),
    };
    if let Some(pre) = pre {
        if pre.is_empty() {
            return false;
        }
        for id in pre.split('.') {
            if id.is_empty()
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            {
                return false;
            }
            if id.bytes().all(|b| b.is_ascii_digit()) && id.len() > 1 && id.starts_with('0') {
                return false;
            }
        }
    }
    let mut parts = core.split('.');
    let (Some(maj), Some(min), Some(pat), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    let valid_num = |s: &str| {
        !s.is_empty()
            && !(s.len() > 1 && s.starts_with('0'))
            && s.bytes().all(|b| b.is_ascii_digit())
            && s.parse::<u64>().is_ok()
    };
    valid_num(maj) && valid_num(min) && valid_num(pat)
}

fn parse_v2_package_lock(
    value: Option<&JsonValue>,
    bundle_host: Option<&str>,
) -> Result<Vec<ManifestLockedPackage>, VerifyError> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    if matches!(value, JsonValue::Null) {
        return Ok(Vec::new());
    }
    let arr = value.as_array().ok_or_else(|| {
        VerifyError::InvalidManifest("`packageLock` must be an array".to_owned())
    })?;
    if arr.len() > MAX_MANIFEST_PACKAGE_LOCK {
        return Err(VerifyError::LimitExceeded {
            what: "packageLock",
            limit: MAX_MANIFEST_PACKAGE_LOCK as u64,
            actual: arr.len() as u64,
        });
    }
    let mut seen_names: BTreeSet<String> = BTreeSet::new();
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let obj = item.as_object().ok_or_else(|| {
            VerifyError::InvalidManifest("`packageLock[]` entries must be objects".to_owned())
        })?;
        for key in obj.keys() {
            if !matches!(
                key.as_str(),
                "name" | "version" | "host" | "sha256" | "dependencies"
            ) {
                return Err(VerifyError::InvalidManifest(format!(
                    "unexpected `packageLock[]` field `{key}`"
                )));
            }
        }
        let name = obj
            .get("name")
            .and_then(JsonValue::as_str)
            .ok_or_else(|| {
                VerifyError::InvalidManifest("`packageLock[]` missing string `name`".to_owned())
            })?;
        if !is_valid_manifest_package_name(name) {
            return Err(VerifyError::InvalidManifest(format!(
                "invalid package name `{name}` in `packageLock`"
            )));
        }
        if !seen_names.insert(name.to_owned()) {
            return Err(VerifyError::InvalidManifest(format!(
                "duplicate package `{name}` in `packageLock`"
            )));
        }
        let version = obj
            .get("version")
            .and_then(JsonValue::as_str)
            .filter(|v| is_valid_strict_semver(v))
            .ok_or_else(|| {
                VerifyError::InvalidManifest(format!(
                    "`packageLock` entry `{name}` missing valid SemVer `version`"
                ))
            })?;
        let host = optional_non_empty_string(obj, "host")?;
        if let Some(h) = &host {
            if !is_valid_manifest_host_contract(h) {
                return Err(VerifyError::InvalidManifest(format!(
                    "`packageLock` entry `{name}` has invalid `host` `{h}`"
                )));
            }
            if bundle_host != Some(h.as_str()) {
                return Err(VerifyError::InvalidManifest(format!(
                    "`packageLock` entry `{name}` requires host `{h}`, which is incompatible with bundle host `{}`",
                    bundle_host.unwrap_or("<none>")
                )));
            }
        }
        let sha256 = obj
            .get("sha256")
            .and_then(JsonValue::as_str)
            .ok_or_else(|| {
                VerifyError::InvalidManifest(format!(
                    "`packageLock` entry `{name}` missing `sha256`"
                ))
            })?;
        if !is_lowercase_sha256_hex(sha256) {
            return Err(VerifyError::InvalidManifest(format!(
                "`packageLock` entry `{name}` has invalid `sha256`"
            )));
        }
        let dependencies = match obj.get("dependencies") {
            None | Some(JsonValue::Null) => Vec::new(),
            Some(raw_deps) => {
                let dep_arr = raw_deps.as_array().ok_or_else(|| {
                    VerifyError::InvalidManifest(format!(
                        "`packageLock` entry `{name}` `dependencies` must be an array"
                    ))
                })?;
                if dep_arr.len() > MAX_MANIFEST_PACKAGE_DEPS {
                    return Err(VerifyError::LimitExceeded {
                        what: "packageLock[].dependencies",
                        limit: MAX_MANIFEST_PACKAGE_DEPS as u64,
                        actual: dep_arr.len() as u64,
                    });
                }
                let mut seen_deps: BTreeSet<String> = BTreeSet::new();
                let mut deps = Vec::with_capacity(dep_arr.len());
                for dep_val in dep_arr {
                    let dep = dep_val.as_str().ok_or_else(|| {
                        VerifyError::InvalidManifest(format!(
                            "`packageLock` entry `{name}` `dependencies[]` must be strings"
                        ))
                    })?;
                    if !is_valid_manifest_package_name(dep) {
                        return Err(VerifyError::InvalidManifest(format!(
                            "`packageLock` entry `{name}` has invalid dependency `{dep}`"
                        )));
                    }
                    if !seen_deps.insert(dep.to_owned()) {
                        return Err(VerifyError::InvalidManifest(format!(
                            "`packageLock` entry `{name}` has duplicate dependency `{dep}`"
                        )));
                    }
                    deps.push(dep.to_owned());
                }
                deps
            }
        };
        out.push(ManifestLockedPackage {
            name: name.to_owned(),
            version: version.to_owned(),
            host,
            sha256: sha256.to_owned(),
            dependencies,
        });
    }

    // Validate dependency closure and acyclicity across the entire `packageLock` graph.
    let mut name_to_idx: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for (idx, pkg) in out.iter().enumerate() {
        name_to_idx.insert(pkg.name.as_str(), idx);
    }
    let mut edges: Vec<Vec<usize>> = Vec::with_capacity(out.len());
    for (idx, pkg) in out.iter().enumerate() {
        let mut adj = Vec::with_capacity(pkg.dependencies.len());
        for dep in &pkg.dependencies {
            let Some(&dep_idx) = name_to_idx.get(dep.as_str()) else {
                return Err(VerifyError::InvalidManifest(format!(
                    "`packageLock` entry `{}` depends on `{dep}`, which is missing from `packageLock`",
                    pkg.name
                )));
            };
            if dep_idx == idx {
                return Err(VerifyError::InvalidManifest(format!(
                    "`packageLock` entry `{}` cannot depend on itself",
                    pkg.name
                )));
            }
            adj.push(dep_idx);
        }
        edges.push(adj);
    }
    // Iterative 3-color DFS (0 = unvisited, 1 = visiting, 2 = done).
    let mut color = vec![0u8; out.len()];
    for start in 0..out.len() {
        if color[start] != 0 {
            continue;
        }
        let mut stack: Vec<(usize, usize)> = vec![(start, 0)];
        color[start] = 1;
        while let Some((node, edge_pos)) = stack.last_mut() {
            let cur = *node;
            if *edge_pos < edges[cur].len() {
                let next = edges[cur][*edge_pos];
                *edge_pos += 1;
                match color[next] {
                    0 => {
                        color[next] = 1;
                        stack.push((next, 0));
                    }
                    1 => {
                        return Err(VerifyError::InvalidManifest(format!(
                            "`packageLock` contains a dependency cycle involving `{}`",
                            out[next].name
                        )));
                    }
                    _ => {}
                }
            } else {
                color[cur] = 2;
                stack.pop();
            }
        }
    }

    Ok(out)
}

fn is_valid_manifest_capability_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    let Some(&first) = bytes.first() else {
        return false;
    };
    if bytes.len() > MAX_MANIFEST_CAPABILITY_BYTES || !first.is_ascii_lowercase() {
        return false;
    }
    let Some(&last) = bytes.last() else {
        return false;
    };
    if matches!(last, b'.' | b'/' | b'-') {
        return false;
    }
    let mut has_dot = false;
    let mut prev = 0u8;
    for &b in bytes {
        let ok = b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-' | b'.' | b'/');
        if !ok {
            return false;
        }
        if b == b'.' {
            has_dot = true;
            if matches!(prev, b'.' | b'/') {
                return false;
            }
        }
        if b == b'/' && matches!(prev, b'/' | b'.') {
            return false;
        }
        prev = b;
    }
    has_dot
}

fn is_valid_manifest_widget_tag(tag: &str) -> bool {
    if tag.is_empty() || tag.len() > MAX_MANIFEST_WIDGET_BYTES || tag.contains("--") {
        return false;
    }
    let Some((prefix, rest)) = tag.split_once('-') else {
        return false;
    };
    let Some(&first) = prefix.as_bytes().first() else {
        return false;
    };
    if !first.is_ascii_lowercase() {
        return false;
    }
    if !prefix
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    {
        return false;
    }
    !rest.is_empty()
        && !rest.starts_with('-')
        && !rest.ends_with('-')
        && rest
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn parse_v2_capabilities(
    value: Option<&JsonValue>,
) -> Result<(Vec<String>, Vec<String>, Vec<String>), VerifyError> {
    let Some(value) = value else {
        return Ok((Vec::new(), Vec::new(), Vec::new()));
    };
    if matches!(value, JsonValue::Null) {
        return Ok((Vec::new(), Vec::new(), Vec::new()));
    }
    let caps = value.as_object().ok_or_else(|| {
        VerifyError::InvalidManifest("`capabilities` must be an object".to_owned())
    })?;
    let required_capabilities = match caps.get("requiredCapabilities") {
        None | Some(JsonValue::Null) => Vec::new(),
        Some(raw) => {
            let arr = raw.as_array().ok_or_else(|| {
                VerifyError::InvalidManifest(
                    "`capabilities.requiredCapabilities` must be an array".to_owned(),
                )
            })?;
            if arr.len() > MAX_MANIFEST_CAPABILITIES {
                return Err(VerifyError::LimitExceeded {
                    what: "capabilities.requiredCapabilities",
                    limit: MAX_MANIFEST_CAPABILITIES as u64,
                    actual: arr.len() as u64,
                });
            }
            let mut seen: BTreeSet<String> = BTreeSet::new();
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                let id = item.as_str().ok_or_else(|| {
                    VerifyError::InvalidManifest(
                        "`capabilities.requiredCapabilities[]` entries must be strings".to_owned(),
                    )
                })?;
                if !is_valid_manifest_capability_id(id) {
                    return Err(VerifyError::InvalidManifest(format!(
                        "invalid capability identifier `{id}` in `capabilities.requiredCapabilities`"
                    )));
                }
                if !seen.insert(id.to_owned()) {
                    return Err(VerifyError::InvalidManifest(format!(
                        "duplicate capability `{id}` in `capabilities.requiredCapabilities`"
                    )));
                }
                out.push(id.to_owned());
            }
            out
        }
    };
    let libraries = match caps.get("libraries") {
        None | Some(JsonValue::Null) => Vec::new(),
        Some(raw) => {
            let arr = raw.as_array().ok_or_else(|| {
                VerifyError::InvalidManifest("`capabilities.libraries` must be an array".to_owned())
            })?;
            if arr.len() > MAX_MANIFEST_LIBRARIES {
                return Err(VerifyError::LimitExceeded {
                    what: "capabilities.libraries",
                    limit: MAX_MANIFEST_LIBRARIES as u64,
                    actual: arr.len() as u64,
                });
            }
            let mut seen: BTreeSet<String> = BTreeSet::new();
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                let lib = item.as_str().ok_or_else(|| {
                    VerifyError::InvalidManifest(
                        "`capabilities.libraries[]` entries must be strings".to_owned(),
                    )
                })?;
                if lib.trim().is_empty() || lib.len() > MAX_MANIFEST_LIBRARY_PATH_BYTES {
                    return Err(VerifyError::InvalidManifest(format!(
                        "invalid library identifier `{lib}` in `capabilities.libraries`"
                    )));
                }
                if !seen.insert(lib.to_owned()) {
                    return Err(VerifyError::InvalidManifest(format!(
                        "duplicate library `{lib}` in `capabilities.libraries`"
                    )));
                }
                out.push(lib.to_owned());
            }
            out
        }
    };
    let required_widgets = match caps.get("requiredWidgets") {
        None | Some(JsonValue::Null) => Vec::new(),
        Some(raw) => {
            let arr = raw.as_array().ok_or_else(|| {
                VerifyError::InvalidManifest(
                    "`capabilities.requiredWidgets` must be an array".to_owned(),
                )
            })?;
            if arr.len() > MAX_MANIFEST_WIDGETS {
                return Err(VerifyError::LimitExceeded {
                    what: "capabilities.requiredWidgets",
                    limit: MAX_MANIFEST_WIDGETS as u64,
                    actual: arr.len() as u64,
                });
            }
            let mut seen: BTreeSet<String> = BTreeSet::new();
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                let tag = item.as_str().ok_or_else(|| {
                    VerifyError::InvalidManifest(
                        "`capabilities.requiredWidgets[]` entries must be strings".to_owned(),
                    )
                })?;
                if !is_valid_manifest_widget_tag(tag) {
                    return Err(VerifyError::InvalidManifest(format!(
                        "invalid widget tag `{tag}` in `capabilities.requiredWidgets`"
                    )));
                }
                if !seen.insert(tag.to_owned()) {
                    return Err(VerifyError::InvalidManifest(format!(
                        "duplicate widget tag `{tag}` in `capabilities.requiredWidgets`"
                    )));
                }
                out.push(tag.to_owned());
            }
            out
        }
    };
    Ok((required_capabilities, required_widgets, libraries))
}

fn optional_non_empty_string(
    obj: &JsonObject,
    field: &str,
) -> Result<Option<String>, VerifyError> {
    match obj.get(field) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::String(s)) if !s.trim().is_empty() => Ok(Some(s.clone())),
        Some(_) => Err(VerifyError::InvalidManifest(format!(
            "`{field}` must be a non-empty string or null"
        ))),
    }
}

fn parse_file_entry(
    value: &JsonValue,
    label: &str,
    max_file_bytes: u64,
) -> Result<ManifestFile, VerifyError> {
    let obj = value
        .as_object()
        .ok_or_else(|| VerifyError::InvalidManifest(format!("`{label}` must be an object")))?;
    for key in obj.keys() {
        if !matches!(key.as_str(), "key" | "sha256" | "sizeBytes" | "contentType") {
            return Err(VerifyError::InvalidManifest(format!(
                "unexpected field `{key}` in `{label}`"
            )));
        }
    }
    let key = obj
        .get("key")
        .and_then(JsonValue::as_str)
        .ok_or_else(|| VerifyError::InvalidManifest(format!("`{label}.key` must be a string")))?;
    validate_relative_path(key, label)?;
    let sha256 = obj
        .get("sha256")
        .and_then(JsonValue::as_str)
        .ok_or_else(|| {
            VerifyError::InvalidManifest(format!("`{label}.sha256` must be a string"))
        })?;
    if !is_lowercase_sha256_hex(sha256) {
        return Err(VerifyError::InvalidManifest(format!(
            "`{label}.sha256` must be 64 lowercase hex characters"
        )));
    }
    let size_bytes = obj
        .get("sizeBytes")
        .and_then(JsonValue::as_u64)
        .ok_or_else(|| {
            VerifyError::InvalidManifest(format!(
                "`{label}.sizeBytes` must be a non-negative integer"
            ))
        })?;
    if size_bytes > max_file_bytes {
        return Err(VerifyError::LimitExceeded {
            what: "manifest file sizeBytes",
            limit: max_file_bytes,
            actual: size_bytes,
        });
    }
    let content_type = optional_non_empty_string(obj, "contentType")?;
    Ok(ManifestFile {
        key: key.to_owned(),
        sha256: sha256.to_owned(),
        size_bytes,
        content_type,
    })
}

fn parse_assets(
    value: Option<&JsonValue>,
    size_policy: ManifestSizePolicy,
) -> Result<Vec<ManifestAsset>, VerifyError> {
    let raw = value
        .and_then(JsonValue::as_array)
        .ok_or_else(|| VerifyError::InvalidManifest("missing array `assets`".to_owned()))?;
    let mut assets = Vec::with_capacity(raw.len());
    for item in raw {
        let obj = item
            .as_object()
            .ok_or_else(|| VerifyError::InvalidManifest("asset entry must be an object".to_owned()))?;
        for key in obj.keys() {
            if !matches!(
                key.as_str(),
                "path" | "kind" | "key" | "sha256" | "sizeBytes" | "contentType" | "shaderSpec"
            ) {
                return Err(VerifyError::InvalidManifest(format!(
                    "unexpected asset field `{key}`"
                )));
            }
        }
        let path = obj
            .get("path")
            .and_then(JsonValue::as_str)
            .ok_or_else(|| VerifyError::InvalidManifest("asset missing `path`".to_owned()))?;
        validate_relative_path(path, "asset.path")?;
        let kind = obj
            .get("kind")
            .and_then(JsonValue::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| VerifyError::InvalidManifest("asset missing `kind`".to_owned()))?;
        let key = obj
            .get("key")
            .and_then(JsonValue::as_str)
            .ok_or_else(|| VerifyError::InvalidManifest("asset missing `key`".to_owned()))?;
        validate_relative_path(key, "asset.key")?;
        let sha256 = obj
            .get("sha256")
            .and_then(JsonValue::as_str)
            .ok_or_else(|| VerifyError::InvalidManifest("asset missing `sha256`".to_owned()))?;
        if !is_lowercase_sha256_hex(sha256) {
            return Err(VerifyError::InvalidManifest(format!(
                "asset `{path}` has invalid `sha256`"
            )));
        }
        let size_bytes = obj
            .get("sizeBytes")
            .and_then(JsonValue::as_u64)
            .ok_or_else(|| VerifyError::InvalidManifest("asset missing `sizeBytes`".to_owned()))?;
        let asset_limit = size_policy.limit_for_asset_kind(kind);
        if size_bytes > asset_limit {
            return Err(VerifyError::LimitExceeded {
                what: "asset sizeBytes",
                limit: asset_limit,
                actual: size_bytes,
            });
        }
        let content_type = obj
            .get("contentType")
            .and_then(JsonValue::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| VerifyError::InvalidManifest("asset missing `contentType`".to_owned()))?;
        if kind == "shader" && !content_type.eq_ignore_ascii_case("application/octet-stream") {
            return Err(VerifyError::InvalidShaderAsset {
                path: path.to_owned(),
                reason: format!(
                    "shader asset must use `application/octet-stream`, found `{content_type}`"
                ),
            });
        }
        assets.push(ManifestAsset {
            path: path.to_owned(),
            kind: kind.to_owned(),
            key: key.to_owned(),
            sha256: sha256.to_owned(),
            size_bytes,
            content_type: content_type.to_owned(),
        });
    }
    Ok(assets)
}

/// Enforces anti-substitution, anti-rollback, expiration, and runtime-floor
/// rules declared by `policy`.
pub fn enforce_policy(manifest: &ParsedManifest, policy: &VerifyPolicy) -> Result<(), VerifyError> {
    if let Some(expected_id) = &policy.expected_bundle_id {
        match manifest.bundle_id.as_deref() {
            Some(actual) if actual == expected_id => {}
            Some(actual) => {
                return Err(VerifyError::PolicyRejected(format!(
                    "bundleId mismatch (expected `{expected_id}`, found `{actual}`)"
                )));
            }
            None => {
                return Err(VerifyError::PolicyRejected(format!(
                    "manifest omits `bundleId`, but policy requires `{expected_id}`"
                )));
            }
        }
    }
    if let Some(expected_host) = &policy.expected_host {
        match manifest.host.as_deref() {
            Some(actual) if actual == expected_host => {}
            Some(actual) => {
                return Err(VerifyError::PolicyRejected(format!(
                    "host mismatch (expected `{expected_host}`, found `{actual}`)"
                )));
            }
            None => {
                return Err(VerifyError::PolicyRejected(format!(
                    "manifest omits `host`, but policy requires `{expected_host}`"
                )));
            }
        }
    }
    if let Some(min_version) = policy.minimum_version {
        match manifest.version {
            Some(actual) if actual >= min_version => {}
            Some(actual) => {
                return Err(VerifyError::PolicyRejected(format!(
                    "bundle version {actual} is below minimum required version {min_version}"
                )));
            }
            None => {
                return Err(VerifyError::PolicyRejected(format!(
                    "manifest omits `version`, but policy requires >= {min_version}"
                )));
            }
        }
    }
    if policy.enforce_expiration
        && let (Some(expires_str), Some(now_secs)) = (&manifest.expires_at, policy.now_unix_secs)
    {
        let expires_secs = parse_rfc3339_utc_secs(expires_str).ok_or_else(|| {
            VerifyError::InvalidManifest(format!("invalid `expiresAt` timestamp `{expires_str}`"))
        })?;
        let deadline = expires_secs.saturating_add(policy.clock_skew_secs.max(0));
        if now_secs > deadline {
            return Err(VerifyError::PolicyRejected(format!(
                "bundle expired at `{expires_str}`"
            )));
        }
    }
    if let (Some(required), Some(supported)) = (manifest.min_plan_format, policy.supported_plan_format)
        && required > supported
    {
        return Err(VerifyError::PolicyRejected(format!(
            "bundle requires planFormat {required}, runtime supports {supported}"
        )));
    }
    if let (Some(required), Some(supported)) = (manifest.min_engine_api, policy.supported_engine_api)
        && required > supported
    {
        return Err(VerifyError::PolicyRejected(format!(
            "bundle requires engineApi {required}, runtime supports {supported}"
        )));
    }
    if let Some(allowed) = &policy.allowed_capabilities {
        let allowed_set: BTreeSet<&str> = allowed.iter().map(String::as_str).collect();
        for cap in &manifest.required_capabilities {
            if !allowed_set.contains(cap.as_str()) {
                return Err(VerifyError::PolicyRejected(format!(
                    "bundle requires disallowed capability `{cap}`"
                )));
            }
        }
    }
    if let Some(allowed) = &policy.allowed_widgets {
        let allowed_set: BTreeSet<&str> = allowed.iter().map(String::as_str).collect();
        for widget in &manifest.required_widgets {
            if !allowed_set.contains(widget.as_str()) {
                return Err(VerifyError::PolicyRejected(format!(
                    "bundle requires disallowed widget `{widget}`"
                )));
            }
        }
    }
    Ok(())
}

/// Verifies an in-memory file buffer against its declared byte length and
/// SHA-256 digest.
pub fn verify_file_bytes(
    path: &str,
    expected_sha256: &str,
    expected_size: u64,
    bytes: &[u8],
) -> Result<(), VerifyError> {
    if bytes.len() as u64 != expected_size {
        return Err(VerifyError::FileIntegrityMismatch {
            path: path.to_owned(),
            reason: format!("expected {expected_size} bytes, got {}", bytes.len()),
        });
    }
    let actual = sha256_hex(bytes);
    if actual != expected_sha256 {
        return Err(VerifyError::FileIntegrityMismatch {
            path: path.to_owned(),
            reason: format!("expected SHA-256 {expected_sha256}, got {actual}"),
        });
    }
    Ok(())
}

/// Verifies an in-memory shader payload against `asset` metadata (`kind ==
/// "shader"`, `contentType == "application/octet-stream"`, `sizeBytes`, and
/// SHA-256).
pub fn verify_shader_bytes(asset: &ManifestAsset, bytes: &[u8]) -> Result<(), VerifyError> {
    if asset.kind != "shader" {
        return Err(VerifyError::InvalidShaderAsset {
            path: asset.path.clone(),
            reason: format!("expected kind `shader`, found `{}`", asset.kind),
        });
    }
    if !asset.content_type.eq_ignore_ascii_case("application/octet-stream") {
        return Err(VerifyError::InvalidShaderAsset {
            path: asset.path.clone(),
            reason: format!(
                "expected `application/octet-stream`, found `{}`",
                asset.content_type
            ),
        });
    }
    verify_file_bytes(&asset.path, &asset.sha256, asset.size_bytes, bytes)
}

/// Validates that a manifest path/key is a safe, normalized relative path
/// (rejecting empty paths, leading `/`, `..`, `.`, `\`, and NUL bytes).
pub fn validate_relative_path(path: &str, label: &str) -> Result<(), VerifyError> {
    if path.is_empty()
        || path.starts_with('/')
        || path.ends_with('/')
        || path.contains('\\')
        || path.contains('\0')
        || path.contains("//")
    {
        return Err(VerifyError::InvalidManifest(format!(
            "`{label}` contains unsafe or non-normalized path `{path}`"
        )));
    }
    for segment in path.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(VerifyError::InvalidManifest(format!(
                "`{label}` contains unsafe path segment `{segment}` in `{path}`"
            )));
        }
    }
    Ok(())
}

/// Parses a canonical 20-byte whole-second RFC 3339 UTC timestamp
/// (`YYYY-MM-DDTHH:MM:SSZ`) into Unix epoch seconds. Rejects offsets,
/// fractional seconds, and lowercase `t`/`z`.
pub fn parse_rfc3339_utc_secs(input: &str) -> Option<i64> {
    let bytes = input.as_bytes();
    if bytes.len() != 20 {
        return None;
    }
    if bytes.get(4) != Some(&b'-')
        || bytes.get(7) != Some(&b'-')
        || bytes.get(10) != Some(&b'T')
        || bytes.get(13) != Some(&b':')
        || bytes.get(16) != Some(&b':')
        || bytes.get(19) != Some(&b'Z')
    {
        return None;
    }
    let digit_positions = [0usize, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15, 17, 18];
    for pos in digit_positions {
        if !bytes.get(pos).is_some_and(u8::is_ascii_digit) {
            return None;
        }
    }
    let year: i64 = input.get(0..4)?.parse().ok()?;
    let month: u32 = input.get(5..7)?.parse().ok()?;
    let day: u32 = input.get(8..10)?.parse().ok()?;
    let hour: u32 = input.get(11..13)?.parse().ok()?;
    let minute: u32 = input.get(14..16)?.parse().ok()?;
    let second: u32 = input.get(17..19)?.parse().ok()?;
    if !(1..=12).contains(&month) || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let max_day = days_in_month(year, month);
    if day < 1 || day > max_day {
        return None;
    }
    let days = days_from_civil(year, month, day)?;
    let secs = days
        .checked_mul(86_400)?
        .checked_add(i64::from(hour).checked_mul(3_600)?)?
        .checked_add(i64::from(minute).checked_mul(60)?)?
        .checked_add(i64::from(second))?;
    Some(secs)
}

/// Parses an RFC 3339 timestamp for CLI flags (`--now`, `--signed-at`),
/// accepting UTC `Z`/`z`, numeric offsets (`±HH:MM`), and optional fractional
/// seconds (floored to whole Unix epoch seconds, matching JS `toISOString()`).
pub fn parse_rfc3339_timestamp_secs(input: &str) -> Option<i64> {
    let bytes = input.as_bytes();
    if bytes.len() < 20 {
        return None;
    }
    if bytes.get(4) != Some(&b'-')
        || bytes.get(7) != Some(&b'-')
        || !matches!(bytes.get(10), Some(b'T' | b't'))
        || bytes.get(13) != Some(&b':')
        || bytes.get(16) != Some(&b':')
    {
        return None;
    }
    let digit_positions = [0usize, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15, 17, 18];
    for pos in digit_positions {
        if !bytes.get(pos).is_some_and(u8::is_ascii_digit) {
            return None;
        }
    }
    let year: i64 = input.get(0..4)?.parse().ok()?;
    let month: u32 = input.get(5..7)?.parse().ok()?;
    let day: u32 = input.get(8..10)?.parse().ok()?;
    let hour: u32 = input.get(11..13)?.parse().ok()?;
    let minute: u32 = input.get(14..16)?.parse().ok()?;
    let second: u32 = input.get(17..19)?.parse().ok()?;
    if !(1..=12).contains(&month) || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let max_day = days_in_month(year, month);
    if day < 1 || day > max_day {
        return None;
    }

    let mut rest = input.get(19..)?;
    if let Some(after_dot) = rest.strip_prefix('.') {
        let frac_len = after_dot.bytes().take_while(u8::is_ascii_digit).count();
        if frac_len == 0 {
            return None;
        }
        rest = after_dot.get(frac_len..)?;
    }
    let offset_secs: i64 = if matches!(rest, "Z" | "z") {
        0
    } else {
        let rest_bytes = rest.as_bytes();
        if rest_bytes.len() != 6 || rest_bytes.get(3) != Some(&b':') {
            return None;
        }
        let sign: i64 = match rest_bytes.first() {
            Some(b'+') => 1,
            Some(b'-') => -1,
            _ => return None,
        };
        for pos in [1usize, 2, 4, 5] {
            if !rest_bytes.get(pos).is_some_and(u8::is_ascii_digit) {
                return None;
            }
        }
        let off_h: i64 = rest.get(1..3)?.parse().ok()?;
        let off_m: i64 = rest.get(4..6)?.parse().ok()?;
        if off_h > 23 || off_m > 59 {
            return None;
        }
        sign.checked_mul(off_h.checked_mul(3_600)?.checked_add(off_m.checked_mul(60)?)?)?
    };

    let days = days_from_civil(year, month, day)?;
    let local_secs = days
        .checked_mul(86_400)?
        .checked_add(i64::from(hour).checked_mul(3_600)?)?
        .checked_add(i64::from(minute).checked_mul(60)?)?
        .checked_add(i64::from(second))?;
    local_secs.checked_sub(offset_secs)
}

fn is_leap_year(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// Howard Hinnant's civil-date-to-days algorithm (days since 1970-01-01).
fn days_from_civil(year: i64, month: u32, day: u32) -> Option<i64> {
    let y = if month <= 2 { year.checked_sub(1)? } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(month);
    let mp = if m > 2 { m.checked_sub(3)? } else { m.checked_add(9)? };
    let doy = (mp.checked_mul(153)?.checked_add(2)?) / 5 + i64::from(day).checked_sub(1)?;
    let doe = yoe
        .checked_mul(365)?
        .checked_add(yoe / 4)?
        .checked_sub(yoe / 100)?
        .checked_add(doy)?;
    era.checked_mul(146_097)?.checked_add(doe)?.checked_sub(719_468)
}
