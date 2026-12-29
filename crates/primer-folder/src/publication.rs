//! What a host stores of a built folder so a phone can run it: the plan,
//! the views, the server program when there is one, and each file of the
//! folder the views draw, each named by the SHA-256 of its bytes
//! ([`publication`]); and the manifest a phone reads to find them
//! ([`Publication::manifest`]). A publish writes these to its store, and
//! `nux build` writes those a phone reads to a folder, so both name a file
//! the same way.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::fmt::Write as _;

use primer_compile::json_string;
use primer_plan::{AnsweredBy, PLAN_FORMAT_VERSION, Place, SceneAsset, TypeKind};
use sha2::{Digest, Sha256};

use crate::package_graph::LockedPackage;
use crate::{Built, suffix};

/// The schema the Cloud Delivery manifest names, so a phone refuses a shape
/// it does not know.
pub const MANIFEST_SCHEMA: &str = "nuxie.nux-publication.v1";

/// The canonical standalone bundle manifest schema (`nux.bundle.v2`).
pub const BUNDLE_MANIFEST_SCHEMA: &str = "nux.bundle.v2";

/// Minimum Nux engine API level recorded in `nux.bundle.v2` manifests.
pub const ENGINE_API_VERSION: u32 = 4;

/// A compiled Web DOM artifact bound into a `nux.bundle.v2` manifest's
/// `webDom.files[]` array.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebDomFile {
    pub key: String,
    pub content_type: &'static str,
    pub file: Stored,
}

/// Metadata options for emitting a canonical `nux.bundle.v2` manifest via
/// [`Publication::bundle_manifest_v2`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BundleManifestOptions<'a> {
    pub bundle_id: Option<&'a str>,
    pub version: Option<u64>,
    pub mode: &'a str,
    pub host: Option<&'a str>,
    pub created_at: &'a str,
    pub expires_at: Option<&'a str>,
    pub compiler_version: &'a str,
    pub compiler_commit: Option<&'a str>,
    pub web_dom: &'a [WebDomFile],
    pub package_lock: &'a [LockedPackage],
}

/// One file a host stores: its bytes, and the SHA-256 of them as lower
/// case hex, the name the manifest checks them by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stored {
    pub sha256: String,
    pub bytes: Vec<u8>,
}

impl Stored {
    /// `bytes`, named by their SHA-256.
    pub fn of(bytes: Vec<u8>) -> Stored {
        let mut sha256 = String::with_capacity(64);
        for byte in Sha256::digest(&bytes) {
            let _ = write!(sha256, "{byte:02x}");
        }
        Stored { sha256, bytes }
    }
}

/// What a file the views draw is: a picture an `image` or `video` poster
/// shows, a face of a font declared with `font`, a clip a `video` plays, a
/// Luau script a `canvas` runs, or a WGSL shader a script loads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawnKind {
    Picture,
    Font,
    Video,
    Script,
    Shader,
    Model3d,
    Audio,
}

impl DrawnKind {
    /// How the manifest names it.
    pub fn name(self) -> &'static str {
        match self {
            DrawnKind::Picture => "picture",
            DrawnKind::Font => "font",
            DrawnKind::Video => "video",
            DrawnKind::Script => "script",
            DrawnKind::Shader => "shader",
            DrawnKind::Model3d => "model3d",
            DrawnKind::Audio => "audio",
        }
    }
}

/// A file of the folder the views draw, stored. `path` is its path in the
/// folder, which is the name the views give it: a phone asks its host for
/// a file's bytes by it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drawn {
    pub path: String,
    pub kind: DrawnKind,
    /// Its media type, from the end of its name.
    pub content_type: &'static str,
    pub file: Stored,
}

/// Everything a host stores of a built folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Publication {
    pub plan: Stored,
    /// The server program, when a send has steps. A phone never reads it,
    /// so the manifest does not name it.
    pub server: Option<Stored>,
    /// Compiled bounded operations JSON (`operations.json`, `nux.operations.v1`),
    /// present when the program declares at least one `export operation`.
    pub operations: Option<Stored>,
    /// Generated Markdown discovery guide (`SKILL.md`), present when the
    /// program declares at least one `export operation`.
    pub generated_skill_md: Option<Stored>,
    /// Each file the views draw, once, in the order the views number them.
    /// A face the platform fills is no file of the folder, so is not here.
    pub drawn: Vec<Drawn>,
    /// The RSTB v4 shader target profile used to produce compiled shader assets.
    shader_target: scripted_resource_compiler::RstbTargetProfile,
}

/// A file the views draw that the host could not read: its path in the
/// folder, and what the host said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unread {
    pub path: String,
    pub error: String,
}

/// What a file of a publication is, as a host names where it keeps it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Plan,
    Drawn,
}

/// Wraps a compiled script or shader payload in the unsigned runtime
/// `SignedContentHeader` envelope (`[0u8]` prefix + bytes).
fn wrap_unsigned_envelope(compiled: Vec<u8>) -> Vec<u8> {
    let mut out = Vec::with_capacity(compiled.len().saturating_add(1));
    out.push(0);
    out.extend_from_slice(&compiled);
    out
}

/// Compiles a `.wgsl` shader into bare multi-target RSTB v4 bytes before
/// applying the unsigned `SignedContentHeader` envelope.
fn compile_bare_shader_rstb_for_spec(
    source: &str,
    spec: Option<ShaderCompileSpec>,
) -> Result<Vec<u8>, String> {
    match spec {
        Some(ShaderCompileSpec::RawCanvas) => {
            scripted_resource_compiler::assemble_wgsl_publish_shader_artifact(source)
                .map_err(|error| error.to_string())
        }
        Some(ShaderCompileSpec::Hook {
            hook_kind,
            geometry,
        }) => scripted_resource_compiler::assemble_hook_wgsl_publish_artifact(
            source, hook_kind, geometry,
        )
        .map(|artifact| artifact.rstb)
        .map_err(|error| error.to_string()),
        None => scripted_resource_compiler::assemble_auto_wgsl_publish_shader_artifact(source)
            .map_err(|error| error.to_string()),
    }
}

/// Compiles a `.luau` drawing script into the enveloped Luau bytecode bytes
/// accepted by `ScriptAsset::decode`.
pub fn compile_script_asset(source: &str) -> Result<Vec<u8>, String> {
    let bytecode = scripted_resource_compiler::compile_luau_bytecode(source)
        .map_err(|error| error.to_string())?;
    Ok(wrap_unsigned_envelope(bytecode))
}

/// Declared compilation mode for a `.wgsl` shader path in a Primer program.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShaderCompileSpec {
    /// Raw low-level `canvas` WGSL module compiled without hook prelude injection.
    RawCanvas,
    /// Declarative Primer shader hook compiled with its declared hook kind & geometry.
    Hook {
        hook_kind: scripted_resource_compiler::ShaderHookKind,
        geometry: scripted_resource_compiler::ShaderGeometryKind,
    },
}

/// Compiles a `.wgsl` shader into the enveloped multi-target RSTB bytes
/// accepted by `ShaderAsset::decode` across WebGPU, WebGL2, Metal, and Vulkan,
/// honoring an explicit [`ShaderCompileSpec`] when known.
pub fn compile_shader_asset_for_spec(
    source: &str,
    spec: Option<ShaderCompileSpec>,
) -> Result<Vec<u8>, String> {
    compile_shader_asset_for_target(
        source,
        spec,
        scripted_resource_compiler::RstbTargetProfile::All,
    )
}

thread_local! {
    static SHADER_COMPILES: Cell<u64> = const { Cell::new(0) };
}

/// How many underlying WGSL shader compilations have executed on this thread.
/// Intended for tests verifying [`crate::CompiledShaderCache`] hit rates.
#[doc(hidden)]
pub fn shader_compiles_run() -> u64 {
    SHADER_COMPILES.with(Cell::get)
}

/// Compiles a `.wgsl` shader into enveloped RSTB v4 bytes sliced for `target`,
/// honoring an explicit [`ShaderCompileSpec`] when known.
///
/// Always compiles and validates all GPU backends before slicing so authoring
/// and publish diagnostics stay identical across targets. Slicing happens on
/// the bare RSTB container before adding the 1-byte unsigned envelope so a
/// full multi-target container at `MAX_RSTB_BYTES` can still slice cleanly for
/// a single platform while enforcing `MAX_RSTB_BYTES` on the final emitted
/// enveloped asset.
pub fn compile_shader_asset_for_target(
    source: &str,
    spec: Option<ShaderCompileSpec>,
    target: scripted_resource_compiler::RstbTargetProfile,
) -> Result<Vec<u8>, String> {
    SHADER_COMPILES.with(|count| count.set(count.get().saturating_add(1)));
    let bare_rstb = compile_bare_shader_rstb_for_spec(source, spec)?;
    let sliced = scripted_resource_compiler::slice_rstb(&bare_rstb, target)
        .map_err(|error| error.to_string())?;
    let max_bytes = scripted_resource_compiler::MAX_RSTB_BYTES;
    if sliced
        .len()
        .checked_add(1)
        .is_none_or(|enveloped_len| enveloped_len > max_bytes)
    {
        return Err(format!(
            "compiled ShaderAsset envelope exceeds {max_bytes} bytes"
        ));
    }
    Ok(wrap_unsigned_envelope(sliced))
}

/// Compiles a `.wgsl` shader into the enveloped multi-target RSTB bytes
/// accepted by `ShaderAsset::decode` across WebGPU, WebGL2, Metal, and Vulkan.
pub fn compile_shader_asset(source: &str) -> Result<Vec<u8>, String> {
    compile_shader_asset_for_target(
        source,
        None,
        scripted_resource_compiler::RstbTargetProfile::All,
    )
}

/// Compiles a Primer declarative hook `.wgsl` shader (`Surface`, `LayerEffect`,
/// or `Paint`) into enveloped multi-target RSTB v4 + `NXIF` bytes across
/// WebGPU, WebGL2, Apple Metal, and Vulkan SPIR-V.
pub fn compile_hook_shader_asset(
    source: &str,
    hook_kind: scripted_resource_compiler::ShaderHookKind,
    geometry: scripted_resource_compiler::ShaderGeometryKind,
) -> Result<Vec<u8>, String> {
    compile_shader_asset_for_target(
        source,
        Some(ShaderCompileSpec::Hook {
            hook_kind,
            geometry,
        }),
        scripted_resource_compiler::RstbTargetProfile::All,
    )
}

/// What a host stores of `built`, each file the views draw read by `read`
/// from its path in the folder. Canvas `.luau` scripts are compiled into
/// enveloped Luau bytecode and `.wgsl` shaders into enveloped multi-target
/// RSTB payloads before hashing and storage. The first file `read` cannot give
/// or that fails compilation stops it.
pub fn publication(built: &Built, read: impl FnMut(&str) -> Result<Vec<u8>, String>) -> Result<Publication, Unread> {
    publication_for_target(built, scripted_resource_compiler::RstbTargetProfile::All, read)
}

/// Like [`publication`], slicing compiled `.wgsl` RSTB v4 shader payloads to
/// the backend variants and sections required by `shader_target`.
pub fn publication_for_target(
    built: &Built,
    shader_target: scripted_resource_compiler::RstbTargetProfile,
    mut read: impl FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<Publication, Unread> {
    let mut drawn = Vec::new();
    for (path, kind) in built.scene_assets.iter().filter_map(drawn_file) {
        let raw = read(path).map_err(|error| Unread { path: path.clone(), error })?;
        let bytes = match kind {
            DrawnKind::Script => {
                let source = std::str::from_utf8(&raw)
                    .map_err(|_| Unread { path: path.clone(), error: "script is not UTF-8 text".to_owned() })?;
                compile_script_asset(source).map_err(|error| Unread { path: path.clone(), error })?
            }
            DrawnKind::Shader => {
                let source = std::str::from_utf8(&raw)
                    .map_err(|_| Unread { path: path.clone(), error: "shader is not UTF-8 text".to_owned() })?;
                let spec = built.shader_specs.get(path.as_str()).copied();
                compile_shader_asset_for_target(source, spec, shader_target)
                    .map_err(|error| Unread { path: path.clone(), error })?
            }
            DrawnKind::Model3d => {
                validate_model3d_asset(&raw)
                    .map_err(|error| Unread { path: path.clone(), error })?;
                raw
            }
            DrawnKind::Audio => {
                let ext = suffix(path);
                if raw.is_empty() || !crate::is_valid_audio_header(&ext, &raw) {
                    return Err(Unread {
                        path: path.clone(),
                        error: format!("audio file `{path}` does not have a valid `{ext}` header"),
                    });
                }
                raw
            }
            DrawnKind::Picture | DrawnKind::Font | DrawnKind::Video => raw,
        };
        let resolved_ct = if kind == DrawnKind::Picture && crate::media_video_poster_hash(path).is_some() {
            sniff_raster_content_type(&bytes).ok_or_else(|| Unread {
                path: path.clone(),
                error: format!("video poster `{path}` is not a valid PNG, JPEG, or WebP image"),
            })?
        } else {
            content_type(path)
        };
        drawn.push(Drawn { path: path.clone(), kind, content_type: resolved_ct, file: Stored::of(bytes) });
    }
    let (operations, generated_skill_md) = if built.exported_operations.is_empty() {
        (None, None)
    } else {
        let ops_json = built.exported_operations.to_operations_json();
        let mut required_caps: BTreeSet<String> = BTreeSet::new();
        for cap in built.loaded_plan().tables().required_capabilities() {
            required_caps.insert(cap.id().to_owned());
        }
        for cap in &built.required_capabilities {
            required_caps.insert(cap.clone());
        }
        let caps_vec: Vec<String> = required_caps.into_iter().collect();
        let skill_md = built
            .exported_operations
            .render_skill_md(Some(&built.name), &caps_vec);
        (
            Some(Stored::of(ops_json.into_bytes())),
            Some(Stored::of(skill_md.into_bytes())),
        )
    };
    Ok(Publication {
        plan: Stored::of(built.plan.clone()),
        server: built.server.clone().map(Stored::of),
        operations,
        generated_skill_md,
        drawn,
        shader_target,
    })
}

fn sniff_raster_content_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xff, 0xd8]) {
        Some("image/jpeg")
    } else if bytes.get(..4) == Some(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}

/// Validates that `raw` is a well-formed binary glTF 2.0 (`.glb`) 3D model
/// (valid binary GLB container AND full `nux_model3d::read` glTF 2.0 parse)
/// so `primer check`, `primer build`, and hosted publication reject corrupt
/// `.glb` files identically.
pub fn validate_model3d_asset(raw: &[u8]) -> Result<(), String> {
    validate_glb_container(raw)?;
    nux_model3d::read(raw)
        .map(|_| ())
        .map_err(|err| format!("3D model `.glb` failed glTF 2.0 validation: {err}"))
}

/// Validates that `raw` is a structurally well-formed binary glTF 2.0 (`.glb`)
/// container (12-byte header, valid leading JSON chunk, and non-truncated chunk
/// table matching `declared_len`) before publishing a `model3d` asset.
fn validate_glb_container(raw: &[u8]) -> Result<(), String> {
    if raw.len() < 20 {
        return Err("3D model is too small to be a valid `.glb` file".to_owned());
    }
    if raw.get(0..4) != Some(b"glTF") {
        return Err("3D model does not start with the binary glTF (`glTF`) header".to_owned());
    }
    let version = crate::le32(raw, 4)
        .ok_or_else(|| "3D model `.glb` header is truncated".to_owned())?;
    if version != 2 {
        return Err(format!("3D model uses unsupported glTF version {version}; only glTF 2.0 is supported"));
    }
    let declared_len = crate::le32(raw, 8)
        .and_then(|v| usize::try_from(v).ok())
        .ok_or_else(|| "3D model `.glb` header length is invalid".to_owned())?;
    if declared_len < 20 || declared_len > raw.len() {
        return Err("3D model `.glb` header length does not match file size".to_owned());
    }
    let body = raw
        .get(..declared_len)
        .ok_or_else(|| "3D model `.glb` header length exceeds file size".to_owned())?;
    let mut offset = 12usize;
    let mut json_slice: Option<&[u8]> = None;
    while offset < body.len() {
        let chunk_len = crate::le32(body, offset)
            .and_then(|v| usize::try_from(v).ok())
            .ok_or_else(|| "3D model `.glb` contains a truncated chunk header".to_owned())?;
        let chunk_type = crate::le32(body, offset.saturating_add(4))
            .ok_or_else(|| "3D model `.glb` contains a truncated chunk header".to_owned())?;
        let start = offset
            .checked_add(8)
            .ok_or_else(|| "3D model `.glb` chunk offset overflow".to_owned())?;
        let end = start
            .checked_add(chunk_len)
            .filter(|end| *end <= body.len())
            .ok_or_else(|| "3D model `.glb` chunk extends past declared file length".to_owned())?;
        let data = body
            .get(start..end)
            .ok_or_else(|| "3D model `.glb` chunk slice out of bounds".to_owned())?;
        match chunk_type {
            0x4E4F_534A if offset == 12 => {
                if chunk_len == 0 {
                    return Err("3D model `.glb` JSON chunk is empty".to_owned());
                }
                json_slice = Some(data);
            }
            _ if offset == 12 => {
                return Err("3D model `.glb` first chunk is not a JSON chunk".to_owned());
            }
            0x4E4F_534A => {
                return Err("3D model `.glb` contains duplicate JSON chunks".to_owned());
            }
            _ => {}
        }
        offset = end;
    }
    let json_slice = json_slice
        .ok_or_else(|| "3D model `.glb` is missing a valid JSON chunk".to_owned())?;
    let trimmed_nul_len = json_slice
        .len()
        .saturating_sub(json_slice.iter().rev().take_while(|byte| **byte == 0).count());
    let json_bytes = json_slice
        .get(..trimmed_nul_len)
        .ok_or_else(|| "3D model `.glb` JSON chunk is malformed".to_owned())?;
    let json_str = std::str::from_utf8(json_bytes)
        .map_err(|_| "3D model `.glb` JSON chunk is not valid UTF-8".to_owned())?;
    let trimmed = json_str.trim();
    if !trimmed.starts_with('{') || !trimmed.ends_with('}') {
        return Err("3D model `.glb` JSON chunk is not a JSON object".to_owned());
    }
    Ok(())
}

/// A file of the folder the views draw: its path and its kind. None for a
/// face the platform fills, which is no file of the folder.
pub(crate) fn drawn_file(asset: &SceneAsset) -> Option<(&String, DrawnKind)> {
    match asset {
        SceneAsset::Picture { path, .. } => Some((path, DrawnKind::Picture)),
        SceneAsset::Font { path } => Some((path, DrawnKind::Font)),
        SceneAsset::Video { path, .. } => Some((path, DrawnKind::Video)),
        SceneAsset::Script { path } => Some((path, DrawnKind::Script)),
        SceneAsset::Shader { path } => Some((path, DrawnKind::Shader)),
        SceneAsset::Model3d { path } => Some((path, DrawnKind::Model3d)),
        SceneAsset::Audio { path } => Some((path, DrawnKind::Audio)),
        SceneAsset::PlatformFont { .. } => None,
    }
}

/// The media type of a file the views draw, from the end of its name. The
/// compiler takes a file as a picture, a font, a video, a script or a shader
/// only by these ends ([`crate::asset_kind`]); compiled script and shader
/// envelopes are stored as `application/octet-stream`.
fn content_type(path: &str) -> &'static str {
    match suffix(path).as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "glb" => "model/gltf-binary",
        "wav" => "audio/wav",
        "mp3" => "audio/mpeg",
        "ogg" => "audio/ogg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "flac" => "audio/flac",
        "luau" | "wgsl" => "application/octet-stream",
        _ => "application/octet-stream",
    }
}

impl Publication {
    /// Returns the RSTB v4 shader target profile retained by this publication.
    pub const fn shader_target(&self) -> scripted_resource_compiler::RstbTargetProfile {
        self.shader_target
    }

    /// The manifest a phone reads, one JSON value of the schema
    /// [`MANIFEST_SCHEMA`] followed by a line break: the plan, the views,
    /// and each file the views draw as `assets`, each with where the host
    /// keeps it (`key`, which `key` gives for its role and its file), its
    /// SHA-256 and its size in bytes, and a drawn file with its path, its
    /// kind and its media type. What a publish knows of where it published
    /// (the Experience, its version, the environment) is the publisher's
    /// to add beside these.
    pub fn manifest(&self, key: impl Fn(Role, &Stored) -> String) -> String {
        let file = |role: Role, stored: &Stored| entry(&key(role, stored), stored);
        let assets: Vec<String> = self
            .drawn
            .iter()
            .map(|drawn| {
                format!(
                    "{{\"path\":{},\"kind\":{},\"key\":{},\"sha256\":{},\"sizeBytes\":{},\"contentType\":{}}}",
                    json_string(&drawn.path),
                    json_string(drawn.kind.name()),
                    json_string(&key(Role::Drawn, &drawn.file)),
                    json_string(&drawn.file.sha256),
                    drawn.file.bytes.len(),
                    json_string(drawn.content_type)
                )
            })
            .collect();
        format!(
            "{{\"schema\":{},\"plan\":{},\"assets\":[{}]}}\n",
            json_string(MANIFEST_SCHEMA),
            file(Role::Plan, &self.plan),
            assets.join(",")
        )
    }

    /// The canonical standalone bundle manifest (`nux.bundle.v2`), emitted as
    /// compact, deterministic UTF-8 JSON with sorted keys and no trailing
    /// newline. Binds `plan.bin`, all drawn assets (with `shaderSpec` for
    /// compiled shaders), optional `webDom.files[]`, compiler metadata (derived
    /// from [`Self::shader_target`]), runtime floor (`engineApi`, `planFormat`),
    /// and derived `capabilities`.
    pub fn bundle_manifest_v2(
        &self,
        built: &Built,
        key: impl Fn(Role, &Stored) -> String,
        opts: &BundleManifestOptions<'_>,
    ) -> String {
        let mut fields: Vec<String> = Vec::with_capacity(12);

        // 1. "assets"
        let assets: Vec<String> = self
            .drawn
            .iter()
            .map(|drawn| {
                let mut item_fields = vec![
                    format!("\"contentType\":{}", json_string(drawn.content_type)),
                    format!("\"key\":{}", json_string(&key(Role::Drawn, &drawn.file))),
                    format!("\"kind\":{}", json_string(drawn.kind.name())),
                    format!("\"path\":{}", json_string(&drawn.path)),
                    format!("\"sha256\":{}", json_string(&drawn.file.sha256)),
                ];
                if drawn.kind == DrawnKind::Shader {
                    let spec_json = match built.shader_specs.get(&drawn.path).copied() {
                        Some(ShaderCompileSpec::Hook { hook_kind, geometry }) => format!(
                            "{{\"geometry\":{},\"hookKind\":{},\"mode\":\"hook\"}}",
                            json_string(shader_geometry_name(geometry)),
                            json_string(shader_hook_name(hook_kind)),
                        ),
                        Some(ShaderCompileSpec::RawCanvas) | None => {
                            "{\"mode\":\"raw-canvas\"}".to_owned()
                        }
                    };
                    item_fields.push(format!("\"shaderSpec\":{spec_json}"));
                }
                item_fields.push(format!("\"sizeBytes\":{}", drawn.file.bytes.len()));
                format!("{{{}}}", item_fields.join(","))
            })
            .collect();
        fields.push(format!("\"assets\":[{}]", assets.join(",")));

        // 2. "bundleId" (optional)
        if let Some(bundle_id) = opts.bundle_id {
            fields.push(format!("\"bundleId\":{}", json_string(bundle_id)));
        }

        // 3. "capabilities"
        fields.push(format!("\"capabilities\":{}", self.capabilities_json(built)));

        // 4. "compiler"
        let mut compiler_fields = Vec::with_capacity(4);
        if let Some(commit) = opts.compiler_commit {
            compiler_fields.push(format!("\"commit\":{}", json_string(commit)));
        }
        compiler_fields.push("\"name\":\"nux\"".to_owned());
        let shader_targets_json: Vec<String> = self
            .shader_target
            .manifest_shader_targets()
            .iter()
            .map(|target| json_string(target))
            .collect();
        compiler_fields.push(format!("\"shaderTargets\":[{}]", shader_targets_json.join(",")));
        compiler_fields.push(format!("\"version\":{}", json_string(opts.compiler_version)));
        fields.push(format!("\"compiler\":{{{}}}", compiler_fields.join(",")));

        // 5. "createdAt"
        fields.push(format!("\"createdAt\":{}", json_string(opts.created_at)));

        // 6. "expiresAt"
        let expires_json = match opts.expires_at {
            Some(ts) => json_string(ts),
            None => "null".to_owned(),
        };
        fields.push(format!("\"expiresAt\":{expires_json}"));

        // 7. "exportedOperations" (optional)
        if !built.exported_operations.is_empty() {
            let ops_json: Vec<String> = built
                .exported_operations
                .descriptors
                .iter()
                .map(primer_plan::OperationDescriptor::to_json)
                .collect();
            fields.push(format!("\"exportedOperations\":[{}]", ops_json.join(",")));
        }

        // 8. "generatedSkillMd" (optional)
        if let Some(skill) = &self.generated_skill_md {
            fields.push(format!(
                "\"generatedSkillMd\":{{\"contentType\":\"text/markdown; charset=utf-8\",\"key\":\"SKILL.md\",\"sha256\":{},\"sizeBytes\":{}}}",
                json_string(&skill.sha256),
                skill.bytes.len(),
            ));
        }

        // 9. "host" (optional)
        if let Some(host) = opts.host {
            fields.push(format!("\"host\":{}", json_string(host)));
        }

        // 10. "minRuntime"
        fields.push(format!(
            "\"minRuntime\":{{\"engineApi\":{ENGINE_API_VERSION},\"planFormat\":{PLAN_FORMAT_VERSION}}}"
        ));

        // 11. "mode"
        fields.push(format!("\"mode\":{}", json_string(opts.mode)));

        // 12. "operations" (optional)
        if let Some(ops) = &self.operations {
            fields.push(format!(
                "\"operations\":{{\"contentType\":\"application/json\",\"key\":\"operations.json\",\"sha256\":{},\"sizeBytes\":{}}}",
                json_string(&ops.sha256),
                ops.bytes.len(),
            ));
        }

        // 10. "packageLock" (optional; sorted by package name)
        if !opts.package_lock.is_empty() {
            let mut sorted_lock: Vec<&LockedPackage> = opts.package_lock.iter().collect();
            sorted_lock.sort_by(|a, b| a.name.cmp(&b.name));
            let lock_entries: Vec<String> = sorted_lock
                .into_iter()
                .map(|pkg| {
                    let mut deps: Vec<&str> = pkg.dependencies.iter().map(String::as_str).collect();
                    deps.sort_unstable();
                    let deps_json: Vec<String> = deps.into_iter().map(json_string).collect();
                    let host_field = match &pkg.host {
                        Some(host) => format!("\"host\":{},", json_string(host)),
                        None => String::new(),
                    };
                    format!(
                        "{{\"dependencies\":[{}],{host_field}\"name\":{},\"sha256\":{},\"version\":{}}}",
                        deps_json.join(","),
                        json_string(&pkg.name),
                        json_string(&pkg.sha256),
                        json_string(&pkg.version),
                    )
                })
                .collect();
            fields.push(format!("\"packageLock\":[{}]", lock_entries.join(",")));
        }

        // 11. "program"
        let plan_key = key(Role::Plan, &self.plan);
        fields.push(format!(
            "\"program\":{{\"contentType\":\"application/octet-stream\",\"key\":{},\"sha256\":{},\"sizeBytes\":{}}}",
            json_string(&plan_key),
            json_string(&self.plan.sha256),
            self.plan.bytes.len(),
        ));

        // 10. "schema"
        fields.push(format!("\"schema\":{}", json_string(BUNDLE_MANIFEST_SCHEMA)));

        // 11. "version" (optional; omitted when None so strict JSON never sees `"version": null`)
        if let Some(version) = opts.version {
            fields.push(format!("\"version\":{version}"));
        }

        // 12. "webDom" (optional)
        if !opts.web_dom.is_empty() {
            let mut sorted_web: Vec<&WebDomFile> = opts.web_dom.iter().collect();
            sorted_web.sort_by(|a, b| a.key.cmp(&b.key));
            let web_entries: Vec<String> = sorted_web
                .into_iter()
                .map(|item| {
                    format!(
                        "{{\"contentType\":{},\"key\":{},\"sha256\":{},\"sizeBytes\":{}}}",
                        json_string(item.content_type),
                        json_string(&item.key),
                        json_string(&item.file.sha256),
                        item.file.bytes.len(),
                    )
                })
                .collect();
            fields.push(format!("\"webDom\":{{\"files\":[{}]}}", web_entries.join(",")));
        }

        format!("{{{}}}", fields.join(","))
    }

    fn capabilities_json(&self, built: &Built) -> String {
        let tables = built.loaded_plan().tables();

        let mut client_externs: BTreeSet<(Option<&str>, &str, &str)> = BTreeSet::new();
        let mut libraries: BTreeSet<&str> = built.libraries.iter().map(String::as_str).collect();
        for row in &tables.externs {
            if let AnsweredBy::Library(lib_id) = row.by
                && let Some(lib) = tables.string(lib_id)
            {
                libraries.insert(lib);
            }
            if row.place == Place::Client {
                let kind = if row.source { "source" } else { "send" };
                let library = match row.by {
                    AnsweredBy::Library(lib_id) => tables.string(lib_id),
                    AnsweredBy::App | AnsweredBy::Steps | AnsweredBy::Function { .. } => None,
                };
                if let Some(name) = tables.string(row.name) {
                    client_externs.insert((library, kind, name));
                }
            }
        }
        for fact in &tables.facts {
            if let Some(call) = fact.call
                && let Some(lib) = tables.string(call.library)
            {
                libraries.insert(lib);
            }
        }

        let externs_json: Vec<String> = client_externs
            .into_iter()
            .map(|(library, kind, name)| {
                let lib_json = match library {
                    Some(lib) => json_string(lib),
                    None => "null".to_owned(),
                };
                format!(
                    "{{\"kind\":{},\"library\":{lib_json},\"name\":{}}}",
                    json_string(kind),
                    json_string(name),
                )
            })
            .collect();

        let entries_json: Vec<String> = built
            .entry_events
            .iter()
            .map(|(name, params)| {
                let params_json: Vec<String> = params.iter().map(|p| json_string(p)).collect();
                format!(
                    "{{\"name\":{},\"params\":[{}]}}",
                    json_string(name),
                    params_json.join(","),
                )
            })
            .collect();

        let has_model3d = self.drawn.iter().any(|d| d.kind == DrawnKind::Model3d);
        let has_native_shaders = self.shader_target.includes_native_targets()
            && self.drawn.iter().any(|d| d.kind == DrawnKind::Shader);
        let has_scripts = self.drawn.iter().any(|d| d.kind == DrawnKind::Script);

        let libraries_json: Vec<String> = libraries.into_iter().map(json_string).collect();
        let mut required_caps: BTreeSet<&str> = BTreeSet::new();
        for cap in tables.required_capabilities() {
            required_caps.insert(cap.id());
        }
        for cap in &built.required_capabilities {
            required_caps.insert(cap.as_str());
        }
        let required_capabilities_json: Vec<String> = required_caps
            .into_iter()
            .map(json_string)
            .collect();

        let mut required_resources: BTreeSet<(&str, &str)> = BTreeSet::new();
        for resource in &tables.resources {
            if resource.from != Place::Client || !resource.host_sets {
                continue;
            }
            let Some(name) = tables.string(resource.name) else {
                continue;
            };
            if built.builtin_client_resources.contains(name) {
                continue;
            }
            let ty_name = tables.type_kind(resource.ty).map_or("unknown", type_kind_name);
            required_resources.insert((name, ty_name));
        }
        let resources_json: Vec<String> = required_resources
            .into_iter()
            .map(|(name, ty_name)| {
                format!(
                    "{{\"name\":{},\"type\":{}}}",
                    json_string(name),
                    json_string(ty_name),
                )
            })
            .collect();

        let required_widgets_json: Vec<String> = built
            .used_library_widgets
            .iter()
            .map(|tag| json_string(tag))
            .collect();

        let has_haptics_field = if built.has_haptics { "\"hasHaptics\":true," } else { "" };
        let required_capabilities_field = if required_capabilities_json.is_empty() {
            String::new()
        } else {
            format!("\"requiredCapabilities\":[{}],", required_capabilities_json.join(","))
        };
        let required_widgets_field = if required_widgets_json.is_empty() {
            String::new()
        } else {
            format!(",\"requiredWidgets\":[{}]", required_widgets_json.join(","))
        };
        format!(
            "{{\"clientExterns\":[{}],\"entryEvents\":[{}],{has_haptics_field}\"hasModel3d\":{has_model3d},\"hasNativeShaders\":{has_native_shaders},\"hasScripts\":{has_scripts},\"libraries\":[{}],{required_capabilities_field}\"requiredClientResources\":[{}]{required_widgets_field}}}",
            externs_json.join(","),
            entries_json.join(","),
            libraries_json.join(","),
            resources_json.join(","),
        )
    }

    /// The server program's entry, the shape the manifest gives the plan
    /// and the views: where the host keeps it (`key`, which `key` gives
    /// for its file), its SHA-256 and its size in bytes. None when the
    /// program has no server program. The manifest does not name it, since
    /// a phone never reads it: a host keeps this entry beside the manifest.
    pub fn server_file(&self, key: impl Fn(&Stored) -> String) -> Option<String> {
        self.server.as_ref().map(|server| entry(&key(server), server))
    }
}

/// A stored file's entry: `{"key","sha256","sizeBytes"}`.
fn entry(key: &str, stored: &Stored) -> String {
    format!("{{\"key\":{},\"sha256\":{},\"sizeBytes\":{}}}", json_string(key), json_string(&stored.sha256), stored.bytes.len())
}

fn shader_hook_name(kind: scripted_resource_compiler::ShaderHookKind) -> &'static str {
    match kind {
        scripted_resource_compiler::ShaderHookKind::Surface => "surface",
        scripted_resource_compiler::ShaderHookKind::LayerEffect => "layer-effect",
        scripted_resource_compiler::ShaderHookKind::Paint => "paint",
        scripted_resource_compiler::ShaderHookKind::Material3d => "material3d",
    }
}

fn shader_geometry_name(geometry: scripted_resource_compiler::ShaderGeometryKind) -> &'static str {
    match geometry {
        scripted_resource_compiler::ShaderGeometryKind::Quad => "quad",
        scripted_resource_compiler::ShaderGeometryKind::Grid => "grid",
        scripted_resource_compiler::ShaderGeometryKind::Custom => "custom",
    }
}

fn type_kind_name(kind: &TypeKind) -> &'static str {
    match kind {
        TypeKind::Number => "number",
        TypeKind::Boolean => "boolean",
        TypeKind::Text => "string",
        TypeKind::Duration => "duration",
        TypeKind::Moment => "moment",
        TypeKind::Enum { .. } => "enum",
        TypeKind::Shape { .. } => "shape",
        TypeKind::List(_) => "list",
        TypeKind::Optional(_) => "option",
        TypeKind::Map { .. } => "map",
        TypeKind::TaggedEnum { .. } => "tagged_enum",
    }
}
