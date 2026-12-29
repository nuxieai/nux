//! An Experience's folder compiled for a host: the one place that decides
//! how a host hands a folder to the compiler and what it gets back, so
//! `nux check` and every later host compile a folder the same way.
//!
//! A host reads the folder its own way (`nux check` from a disk, a server
//! from its store) and hands in a [`Folder`]: the root's name, the header
//! that names the plan, every source file by its path and text, a row for
//! every other file ([`asset_kind`] says what kind it is from its path and
//! its first bytes), and the drawings of the icons a `symbol` may name
//! ([`drawing_of_line`] reads one from an icon set's line). A host need
//! not hand in every drawing of the six sets: it keeps each set as small
//! files ([`set_files`]) under a folder named by their digest
//! ([`kept_at`]), reads the ones that hold the drawings a program
//! names ([`primer_compile::symbols_named`], [`shards_of`]), and hands in
//! what [`by_name`] finds in them, and the whole of a set where a name is
//! not found, so the answer is the one every drawing gives. [`compile`]
//! checks the folder and writes, in one run of the emitter, everything a
//! host stores or runs: the plan and the server program as bytes, the
//! views ([`views`]), the files the views draw, the warnings, the tests
//! and the names of the views' objects, and the editor's map of where
//! each drawn element is written. [`test`] runs the tests on the
//! machine. [`publication`] gives what a host stores of a built folder so
//! a phone runs it, each file by its SHA-256, and the manifest a phone
//! reads to find them.
//!
//! An Experience is written in Nux when its folder holds the root's file,
//! `main.pr`, at its top ([`is_nux_folder`]).
//!
//! Nothing here reads a disk, a clock or the environment: a host hands in
//! everything, so the crate builds for any target the compiler does.
#![forbid(unsafe_code)]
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

pub mod package_graph;
pub mod project_config;
mod publication;

pub use package_graph::{
    BorrowedExternalPackages, ExternalPackageBuffers, LockedPackage, MAX_DEPENDENCY_DEPTH,
    MAX_PACKAGE_FILES, MAX_RESOLVED_PACKAGES, OwnedExternalAsset, OwnedExternalModule,
    PackageAsset, PackageGraphError, PackageResolver, PackageSnapshot, ResolvedPackageGraph,
    compute_package_sha256, compute_package_sha256_with_assets, resolve_package_graph,
};
pub use publication::{
    BUNDLE_MANIFEST_SCHEMA, BundleManifestOptions, Drawn, DrawnKind, ENGINE_API_VERSION,
    MANIFEST_SCHEMA, Publication, Role, ShaderCompileSpec, Stored, Unread, WebDomFile,
    compile_hook_shader_asset, compile_script_asset, compile_shader_asset,
    compile_shader_asset_for_spec, compile_shader_asset_for_target, publication,
    publication_for_target, shader_compiles_run, validate_model3d_asset,
};
pub use scripted_resource_compiler::{RstbTargetProfile, ShaderGeometryKind, ShaderHookKind};
pub use nux_machine::{HOLDOUT_VARIANT_ID, PlanExperiment, PlanExperimentVariant};
pub use primer_compile::{
    CapabilityPattern, CatalogSpec, CoreCapability, DeclaredNeeds, ExternalModule, HostFeatures,
    PACKAGE_ASSET_PREFIX, PORTABLE_NUX_APP_ITEMS, ServerReadCall, ServerReadContainerKind,
    ServerReadGroup, ShippedAdmission, is_reserved_package_name, is_valid_capability_id,
    is_valid_host_contract, is_valid_package_name, package_asset_path,
};
pub use primer_plan::AdmissionBudget;
pub use primer_plan::Goal;
/// A file the views draw, as [`Built::scene_assets`] lists them.
pub use primer_plan::SceneAsset;

use core::fmt;
use std::fmt::Write as _;

use primer_compile::checked::Checked;
use primer_compile::map::Map;
use primer_compile::refusals::{Fault, Refused, Stage};
use primer_compile::syntax::Span;
use primer_compile::warnings::Warnings;
use primer_compile::{
    Asset, AssetKind, CheckOptions, CompiledRecording, CompiledTest, Drawing, ExternalPackages,
    Header, MediaStep, MediaSummaryRow, ResolvedMedia, SvgMetrics, TestKind, UnusedComponent,
    UnusedMediaResource, check_in_with_media, check_with_options, emit_for_host, emit_preview,
};
use primer_plan::{BytesError, Place, Plan, SceneNames, encode_plan};
use sha2::{Digest, Sha256};

/// The root every Experience's program starts from, by its path in the
/// folder without [`SOURCE`].
pub const ROOT: &str = "main";

/// What a source file's name ends with.
pub const SOURCE: &str = ".pr";

/// What a Luau script file's name ends with.
pub const SCRIPT: &str = ".luau";

/// What a WGSL shader file's name ends with.
pub const SHADER: &str = ".wgsl";

/// The record file in an Experience's folder that records generated media
/// results and which result is chosen, keyed by each step's recipe hash.
pub const MEDIA_LOCK_PATH: &str = "media.lock";

/// The schema version written in [`MEDIA_LOCK_PATH`].
pub const MEDIA_LOCK_SCHEMA: &str = "nuxie.media-lock.v1";

/// The virtual asset path prefix for chosen generated media results handed to
/// the compiler beside the folder's files.
pub const MEDIA_ASSET_PREFIX: &str = ".nuxie/media/";

/// Builds the virtual asset path for a generated media result kept by SHA-256
/// `hash` and media type `content_type`.
pub fn media_asset_path(hash: &str, content_type: &str) -> String {
    let base = content_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let ext = match base.as_str() {
        "image/jpeg" | "image/jpg" => "jpg",
        "image/webp" => "webp",
        "video/mp4" => "mp4",
        "video/quicktime" => "mov",
        "video/webm" => "webm",
        "model/gltf-binary" => "glb",
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/mp4" | "audio/x-m4a" | "audio/m4a" => "m4a",
        "audio/aac" => "aac",
        "audio/wav" | "audio/x-wav" | "audio/wave" => "wav",
        "audio/flac" | "audio/x-flac" => "flac",
        "audio/ogg" => "ogg",
        _ => "png",
    };
    format!("{MEDIA_ASSET_PREFIX}{hash}.{ext}")
}

/// Extracts the 64-character lowercase hex SHA-256 from a virtual media asset
/// path produced by [`media_asset_path`], or `None` for any other path.
pub fn media_asset_hash(path: &str) -> Option<&str> {
    let rest = path.strip_prefix(MEDIA_ASSET_PREFIX)?;
    let (hash, _) = rest.rsplit_once('.')?;
    (hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))).then_some(hash)
}

/// Extracts the 64-character lowercase hex video SHA-256 from a generated
/// video's virtual poster path (`.nuxie/media/<hash>.<ext>.poster.jpg`), or
/// `None` for any other path.
pub fn media_video_poster_hash(path: &str) -> Option<&str> {
    let video_path = path.strip_suffix(".poster.jpg")?;
    let ext = suffix(video_path);
    VIDEO_SUFFIXES.contains(&ext.as_str()).then(|| media_asset_hash(video_path)).flatten()
}

/// Whether the folder whose files are at `paths` is an Experience written
/// in Nux: it holds the root's file, `main.pr`, at its top. Each path is
/// a file's path inside the folder, with `/` between its parts.
pub fn is_nux_folder<'a>(paths: impl IntoIterator<Item = &'a str>) -> bool {
    is_nux_folder_with_config(paths, None)
}

/// Whether the folder whose files are at `paths` holds the configured Primer
/// root `.pr` file (`[app].root` in `nux.toml`, defaulting to `main.pr`).
pub fn is_nux_folder_with_config<'a>(
    paths: impl IntoIterator<Item = &'a str>,
    config: Option<&project_config::ProjectConfig>,
) -> bool {
    let root_source = project_config::folder_root_source(config);
    paths.into_iter().any(|path| path == root_source)
}

/// The names a picture's file ends in, a font's, a video's, and a shader's, in lower case.
const PICTURE_SUFFIXES: &[&str] = &["png", "jpg", "jpeg", "webp"];
const FONT_SUFFIXES: &[&str] = &["ttf", "otf"];
const VIDEO_SUFFIXES: &[&str] = &["mp4", "mov", "webm"];
const SHADER_SUFFIXES: &[&str] = &["wgsl"];
const MODEL3D_SUFFIXES: &[&str] = &["glb"];
const AUDIO_SUFFIXES: &[&str] = &["wav", "mp3", "ogg", "m4a", "aac", "flac"];

/// How much of a file [`asset_kind`] reads, at most, for a picture's
/// header: what a JPEG's segments before its frame header take, with room
/// to spare.
pub const HEADER_BYTES: u64 = 4 << 20;

/// What `path`'s name ends in after its last `.`, in lower case.
fn suffix(path: &str) -> String {
    path.rsplit_once('.').map(|(_, suffix)| suffix.to_ascii_lowercase()).unwrap_or_default()
}

/// Whether [`asset_kind`] reads the first bytes of the file at `path`:
/// a picture's, video's, or `.glb` 3D model's, by its name. A host that reads
/// a file only when it must asks this first, and hands in no bytes otherwise.
pub fn reads_header(path: &str) -> bool {
    let ext = suffix(path);
    PICTURE_SUFFIXES.contains(&ext.as_str())
        || VIDEO_SUFFIXES.contains(&ext.as_str())
        || MODEL3D_SUFFIXES.contains(&ext.as_str())
        || AUDIO_SUFFIXES.contains(&ext.as_str())
}

/// What kind of file the one at `path` is, as the compiler takes it in
/// its row ([`Asset`]): by its name, and a picture's, video's, or `.glb`
/// model's by its first bytes, `header`, up to [`HEADER_BYTES`] of them.
/// A picture, video, or `.glb` whose header is invalid is another kind of
/// file, as the phone's import would not take it.
pub fn asset_kind(path: &str, header: &[u8]) -> AssetKind {
    let ext = suffix(path);
    if PICTURE_SUFFIXES.contains(&ext.as_str()) {
        match picture_size(header) {
            Some((width, height)) => AssetKind::Picture { width, height },
            None => AssetKind::Other,
        }
    } else if VIDEO_SUFFIXES.contains(&ext.as_str()) {
        match video_size(header) {
            Some((width, height)) => AssetKind::Video { width, height },
            None => AssetKind::Other,
        }
    } else if FONT_SUFFIXES.contains(&ext.as_str()) {
        AssetKind::Font
    } else if SHADER_SUFFIXES.contains(&ext.as_str()) {
        AssetKind::Shader
    } else if MODEL3D_SUFFIXES.contains(&ext.as_str()) {
        if is_valid_glb_header(header) {
            AssetKind::Model3d
        } else {
            AssetKind::Other
        }
    } else if AUDIO_SUFFIXES.contains(&ext.as_str()) {
        if is_valid_audio_header(&ext, header) {
            AssetKind::Audio
        } else {
            AssetKind::Other
        }
    } else {
        AssetKind::Other
    }
}

/// Validates that `header` begins a recognized audio container for extension `ext`.
pub(crate) fn is_valid_audio_header(ext: &str, header: &[u8]) -> bool {
    match ext {
        "wav" => header.len() >= 12 && header.get(0..4) == Some(b"RIFF") && header.get(8..12) == Some(b"WAVE"),
        "ogg" => header.len() >= 4 && header.get(0..4) == Some(b"OggS"),
        "flac" => header.len() >= 4 && header.get(0..4) == Some(b"fLaC"),
        "mp3" => {
            header.get(0..3) == Some(b"ID3")
                || matches!(
                    (header.first(), header.get(1), header.get(2)),
                    (Some(&0xFF), Some(&b1), Some(&b2))
                        if (b1 & 0xE0) == 0xE0
                            && (b1 & 0x18) != 0x08
                            && (b1 & 0x06) == 0x02
                            && (b2 & 0xF0) != 0xF0
                            && (b2 & 0x0C) != 0x0C
                )
        }
        "m4a" => header.len() >= 8 && header.get(4..8) == Some(b"ftyp"),
        "aac" => {
            matches!(
                (header.first(), header.get(1)),
                (Some(&0xFF), Some(&b1)) if (b1 & 0xF6) == 0xF0
            ) || header.get(0..4) == Some(b"ADIF")
                || header.get(0..3) == Some(b"ID3")
        }
        _ => false,
    }
}

/// Validates that `header` (at least the first 20 bytes, up to [`HEADER_BYTES`])
/// begins a structurally valid binary glTF 2.0 (`.glb`) container: `glTF` magic,
/// version 2, plausible total length, and a leading `JSON` chunk (verified as a
/// UTF-8 JSON object when the JSON chunk lies within `header`).
pub(crate) fn is_valid_glb_header(header: &[u8]) -> bool {
    if header.len() < 20 {
        return false;
    }
    if header.get(0..4) != Some(b"glTF") {
        return false;
    }
    let Some(version) = le32(header, 4) else {
        return false;
    };
    if version != 2 {
        return false;
    }
    let Some(declared_len) = le32(header, 8).and_then(|v| usize::try_from(v).ok()) else {
        return false;
    };
    if declared_len < 20 {
        return false;
    }
    let Some(json_len) = le32(header, 12).and_then(|v| usize::try_from(v).ok()) else {
        return false;
    };
    let Some(chunk_type) = le32(header, 16) else {
        return false;
    };
    let Some(json_end) = 20usize.checked_add(json_len) else {
        return false;
    };
    if chunk_type != 0x4E4F_534A || json_len == 0 || json_end > declared_len {
        return false;
    }
    if let Some(json_slice) = header.get(20..json_end) {
        let trimmed_nul_len = json_slice
            .len()
            .saturating_sub(json_slice.iter().rev().take_while(|byte| **byte == 0).count());
        let Some(json_bytes) = json_slice.get(..trimmed_nul_len) else {
            return false;
        };
        let Ok(json_str) = std::str::from_utf8(json_bytes) else {
            return false;
        };
        let trimmed = json_str.trim();
        if !trimmed.starts_with('{') || !trimmed.ends_with('}') {
            return false;
        }
    }
    true
}

/// When an MP4 or MOV file's `moov` box sits past the first `header` bytes
/// (for instance after a large `mdat` box), returns the byte offset in the
/// file where the next top-level box begins so the host can read from
/// there and pass those bytes to [`asset_kind_from_offset`].
pub fn video_tail_offset(path: &str, header: &[u8]) -> Option<u64> {
    let ext = suffix(path);
    if ext != "mp4" && ext != "mov" {
        return None;
    }
    if video_size(header).is_some() {
        return None;
    }
    isobmff_next_past(header)
}

/// Reads a video's kind from a slice that begins at an offset returned by
/// [`video_tail_offset`].
pub fn asset_kind_from_offset(path: &str, slice: &[u8]) -> AssetKind {
    let ext = suffix(path);
    if ext != "mp4" && ext != "mov" {
        return AssetKind::Other;
    }
    match isobmff_size(slice) {
        Some((width, height)) => AssetKind::Video { width, height },
        None => AssetKind::Other,
    }
}

/// A picture's width and height in pixels, from the header of a PNG, a
/// JPEG or a WebP file, told apart by their first bytes as the phone's
/// reader tells them apart; none for any other bytes, or a size of 0.
fn picture_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let size = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        png_size(bytes)
    } else if bytes.starts_with(&[0xff, 0xd8]) {
        jpeg_size(bytes)
    } else if bytes.get(..4) == Some(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        webp_size(bytes)
    } else {
        None
    };
    size.filter(|(width, height)| *width > 0 && *height > 0)
}

/// A video's width and height in pixels, from the header of an MP4/MOV
/// (ISO BMFF) or WebM (EBML) file, told apart by their first bytes; none
/// for any other bytes, or a size of 0.
fn video_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let size = if bytes.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
        webm_size(bytes)
    } else {
        isobmff_size(bytes)
    };
    size.filter(|(width, height)| *width > 0 && *height > 0)
}

fn be64(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(bytes.get(at..at.checked_add(8)?)?.try_into().ok()?))
}

fn be32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn be16(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from(u16::from_be_bytes(bytes.get(at..at.checked_add(2)?)?.try_into().ok()?)))
}

fn le16(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from(u16::from_le_bytes(bytes.get(at..at.checked_add(2)?)?.try_into().ok()?)))
}

fn le24(bytes: &[u8], at: usize) -> Option<u32> {
    let [a, b, c]: [u8; 3] = bytes.get(at..at.checked_add(3)?)?.try_into().ok()?;
    Some(u32::from_le_bytes([a, b, c, 0]))
}

pub(crate) fn le32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

/// A PNG's size: its first chunk is its header, `IHDR`, width then height.
fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    (bytes.get(12..16) == Some(b"IHDR")).then_some(())?;
    Some((be32(bytes, 16)?, be32(bytes, 20)?))
}

/// A JPEG's size: from its frame header, the first `SOF` segment, found by
/// walking the segments before it.
fn jpeg_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut at = 2usize;
    loop {
        // Each segment starts with `0xff`, any number of them, then its
        // marker.
        while bytes.get(at) == Some(&0xff) {
            at = at.checked_add(1)?;
        }
        let marker = *bytes.get(at)?;
        match marker {
            // Markers with no length: the restarts, and `TEM`.
            0x01 | 0xd0..=0xd7 => at = at.checked_add(1)?,
            // The image's end, or its scan, before any frame header.
            0xd9 | 0xda => return None,
            // A frame header: its length, precision, height, then width.
            0xc0..=0xcf if !matches!(marker, 0xc4 | 0xc8 | 0xcc) => {
                return Some((be16(bytes, at.checked_add(6)?)?, be16(bytes, at.checked_add(4)?)?));
            }
            _ => {
                let length = usize::try_from(be16(bytes, at.checked_add(1)?)?).ok()?;
                at = at.checked_add(1)?.checked_add(length)?;
            }
        }
    }
}

/// A WebP's size, from its first chunk: lossy (`VP8 `), lossless (`VP8L`)
/// or extended (`VP8X`).
fn webp_size(bytes: &[u8]) -> Option<(u32, u32)> {
    match bytes.get(12..16)? {
        b"VP8 " => {
            (bytes.get(23..26) == Some(&[0x9d, 0x01, 0x2a][..])).then_some(())?;
            Some((le16(bytes, 26)? & 0x3fff, le16(bytes, 28)? & 0x3fff))
        }
        b"VP8L" => {
            (bytes.get(20) == Some(&0x2f)).then_some(())?;
            let bits = u32::from_le_bytes(bytes.get(21..25)?.try_into().ok()?);
            Some(((bits & 0x3fff).checked_add(1)?, (bits.checked_shr(14)? & 0x3fff).checked_add(1)?))
        }
        b"VP8X" => Some((le24(bytes, 24)?.checked_add(1)?, le24(bytes, 27)?.checked_add(1)?)),
        _ => None,
    }
}

/// Top-level box header in an ISO BMFF (MP4 / QuickTime MOV) stream:
/// `(fourcc, payload_offset, total_box_size)`.
fn isobmff_box_header(bytes: &[u8], at: usize) -> Option<([u8; 4], usize, u64)> {
    let size32 = be32(bytes, at)?;
    let kind: [u8; 4] = bytes.get(at.checked_add(4)?..at.checked_add(8)?)?.try_into().ok()?;
    if size32 == 1 {
        let size64 = be64(bytes, at.checked_add(8)?)?;
        (size64 >= 16).then_some(())?;
        Some((kind, at.checked_add(16)?, size64))
    } else if size32 == 0 {
        let rest = u64::try_from(bytes.len().checked_sub(at)?).ok()?;
        (rest >= 8).then_some(())?;
        Some((kind, at.checked_add(8)?, rest))
    } else if size32 >= 8 {
        Some((kind, at.checked_add(8)?, u64::from(size32)))
    } else {
        None
    }
}

/// Whether `kind` is a valid top-level ISO BMFF / QuickTime box.
fn is_isobmff_top_box(kind: &[u8; 4]) -> bool {
    matches!(kind, b"ftyp" | b"moov" | b"mdat" | b"free" | b"skip" | b"wide" | b"pnot" | b"uuid" | b"meta" | b"styp" | b"moof")
}

/// Walks top-level ISO BMFF boxes in `bytes` and returns the offset of the
/// next box to read when `moov` sits past or straddles the end of `bytes`
/// (including a box header that straddles the end of the read prefix).
fn isobmff_next_past(bytes: &[u8]) -> Option<u64> {
    let (first_kind, _, _) = isobmff_box_header(bytes, 0)?;
    if !is_isobmff_top_box(&first_kind) {
        return None;
    }
    let len = u64::try_from(bytes.len()).ok()?;
    let mut at = 0usize;
    for _ in 0..256 {
        if at >= bytes.len() {
            return (at > 0).then_some(len);
        }
        let Some((kind, _, total)) = isobmff_box_header(bytes, at) else {
            // A box header straddling the end of the read prefix (fewer than
            // 16 bytes remain after at least one valid top-level box): re-read
            // starting at `at` so the full header is visible.
            return (at > 0 && bytes.len().checked_sub(at)? < 16).then(|| u64::try_from(at).ok()).flatten();
        };
        if !is_isobmff_top_box(&kind) {
            return None;
        }
        let end = u64::try_from(at).ok()?.checked_add(total)?;
        if end > len {
            // If `moov` itself straddles the read prefix, re-read from `moov`'s
            // own start offset instead of skipping past it.
            return if &kind == b"moov" { u64::try_from(at).ok() } else { Some(end) };
        }
        // A `size == 0` box runs to EOF: a truncated `moov` may still hold
        // unread tracks past `bytes.len()`, while any other box leaves none after it.
        if be32(bytes, at) == Some(0) {
            return (&kind == b"moov" && at > 0).then(|| u64::try_from(at).ok()).flatten();
        }
        at = usize::try_from(end).ok()?;
    }
    None
}

/// An MP4 or MOV video's display pixel size from its `moov` -> `trak` ->
/// `tkhd` (respecting 90°/270° rotation in the track display matrix, and
/// skipping non-video tracks when `mdia` -> `hdlr` says so).
fn isobmff_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let (first_kind, _, _) = isobmff_box_header(bytes, 0)?;
    if !is_isobmff_top_box(&first_kind) {
        return None;
    }
    let mut at = 0usize;
    for _ in 0..256 {
        if at >= bytes.len() {
            return None;
        }
        let (kind, payload_start, total) = isobmff_box_header(bytes, at)?;
        let end = usize::try_from(u64::try_from(at).ok()?.checked_add(total)?).ok()?;
        let payload = bytes.get(payload_start..end.min(bytes.len()))?;
        if &kind == b"moov" {
            if let Some(size) = moov_size(payload) {
                return Some(size);
            }
        }
        if end > bytes.len() {
            return None;
        }
        at = end;
    }
    None
}

fn moov_size(moov: &[u8]) -> Option<(u32, u32)> {
    let mut at = 0usize;
    for _ in 0..256 {
        if at >= moov.len() {
            return None;
        }
        let (kind, payload_start, total) = isobmff_box_header(moov, at)?;
        let end = usize::try_from(u64::try_from(at).ok()?.checked_add(total)?).ok()?;
        let payload = moov.get(payload_start..end.min(moov.len()))?;
        if &kind == b"trak" {
            if let Some(size) = trak_size(payload) {
                return Some(size);
            }
        }
        if end > moov.len() {
            return None;
        }
        at = end;
    }
    None
}

fn trak_size(trak: &[u8]) -> Option<(u32, u32)> {
    let mut tkhd = None;
    let mut is_video = None;
    let mut at = 0usize;
    for _ in 0..256 {
        if at >= trak.len() {
            break;
        }
        let (kind, payload_start, total) = isobmff_box_header(trak, at)?;
        let end = usize::try_from(u64::try_from(at).ok()?.checked_add(total)?).ok()?;
        let payload = trak.get(payload_start..end.min(trak.len()))?;
        if &kind == b"tkhd" {
            tkhd = tkhd_size(payload);
        } else if &kind == b"mdia" {
            is_video = mdia_is_video(payload);
        }
        if end > trak.len() {
            break;
        }
        at = end;
    }
    if is_video == Some(false) {
        return None;
    }
    tkhd.filter(|(w, h)| *w > 0 && *h > 0)
}

fn mdia_is_video(mdia: &[u8]) -> Option<bool> {
    let mut at = 0usize;
    for _ in 0..256 {
        if at >= mdia.len() {
            return None;
        }
        let (kind, payload_start, total) = isobmff_box_header(mdia, at)?;
        let end = usize::try_from(u64::try_from(at).ok()?.checked_add(total)?).ok()?;
        let payload = mdia.get(payload_start..end.min(mdia.len()))?;
        if &kind == b"hdlr" {
            return Some(payload.get(8..12) == Some(b"vide"));
        }
        if end > mdia.len() {
            return None;
        }
        at = end;
    }
    None
}

fn tkhd_size(payload: &[u8]) -> Option<(u32, u32)> {
    let version = *payload.first()?;
    let (matrix_at, size_at) = match version {
        0 => (40usize, 76usize),
        1 => (52usize, 88usize),
        _ => return None,
    };
    let width = be32(payload, size_at)?.checked_shr(16)?;
    let height = be32(payload, size_at.checked_add(4)?)?.checked_shr(16)?;
    let a = be32(payload, matrix_at)?;
    let b = be32(payload, matrix_at.checked_add(4)?)?;
    let c = be32(payload, matrix_at.checked_add(12)?)?;
    let d = be32(payload, matrix_at.checked_add(16)?)?;
    if a == 0 && d == 0 && b != 0 && c != 0 {
        Some((height, width))
    } else {
        Some((width, height))
    }
}

/// Reads an EBML element ID (1 to 4 bytes, preserving the marker bit).
fn ebml_id(bytes: &[u8], at: usize) -> Option<(u32, usize)> {
    let first = *bytes.get(at)?;
    if first == 0 {
        return None;
    }
    let width = usize::try_from(first.leading_zeros()).ok()?.checked_add(1)?;
    if width > 4 {
        return None;
    }
    let slice = bytes.get(at..at.checked_add(width)?)?;
    let mut id = 0u32;
    for &byte in slice {
        id = id.checked_shl(8)? | u32::from(byte);
    }
    Some((id, at.checked_add(width)?))
}

/// Reads an EBML VINT data size (1 to 8 bytes). Returns `None` for the size
/// when all data bits are 1 (unknown/streaming size).
fn ebml_size(bytes: &[u8], at: usize) -> Option<(Option<u64>, usize)> {
    let first = *bytes.get(at)?;
    if first == 0 {
        return None;
    }
    let width = usize::try_from(first.leading_zeros()).ok()?.checked_add(1)?;
    if width > 8 {
        return None;
    }
    let slice = bytes.get(at..at.checked_add(width)?)?;
    let mask = 0xffu8.checked_shr(u32::try_from(width).ok()?).unwrap_or(0);
    let mut value = u64::from(first & mask);
    let mut all_ones = (first & mask) == mask;
    for &byte in slice.get(1..)? {
        value = value.checked_shl(8)? | u64::from(byte);
        if byte != 0xff {
            all_ones = false;
        }
    }
    let size = if all_ones { None } else { Some(value) };
    Some((size, at.checked_add(width)?))
}

fn ebml_uint(bytes: &[u8]) -> Option<u32> {
    if bytes.is_empty() || bytes.len() > 8 {
        return None;
    }
    let mut value = 0u64;
    for &byte in bytes {
        value = value.checked_shl(8)? | u64::from(byte);
    }
    u32::try_from(value).ok()
}

/// A WebM (EBML/Matroska) video's pixel size from `Segment` -> `Tracks` ->
/// `TrackEntry` -> `Video` (`PixelWidth` `0xB0`, `PixelHeight` `0xBA`).
fn webm_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let (id, after_id) = ebml_id(bytes, 0)?;
    if id != 0x1a45_dfa3 {
        return None;
    }
    let (header_len, after_len) = ebml_size(bytes, after_id)?;
    let mut at = after_len.checked_add(usize::try_from(header_len?).ok()?)?;
    for _ in 0..64 {
        if at >= bytes.len() {
            return None;
        }
        let (seg_id, after_seg_id) = ebml_id(bytes, at)?;
        let (seg_len, body_start) = ebml_size(bytes, after_seg_id)?;
        let end = match seg_len {
            Some(len) => usize::try_from(u64::try_from(body_start).ok()?.checked_add(len)?).ok()?.min(bytes.len()),
            None => bytes.len(),
        };
        if seg_id == 0x1853_8067 {
            return webm_segment_size(bytes.get(body_start..end)?);
        }
        if end <= at {
            return None;
        }
        at = end;
    }
    None
}

fn webm_segment_size(segment: &[u8]) -> Option<(u32, u32)> {
    let mut at = 0usize;
    for _ in 0..256 {
        if at >= segment.len() {
            return None;
        }
        let (id, after_id) = ebml_id(segment, at)?;
        let (len, body_start) = ebml_size(segment, after_id)?;
        let end = match len {
            Some(len) => usize::try_from(u64::try_from(body_start).ok()?.checked_add(len)?).ok()?.min(segment.len()),
            None => segment.len(),
        };
        if id == 0x1654_ae6b {
            return webm_tracks_size(segment.get(body_start..end)?);
        }
        if end <= at {
            return None;
        }
        at = end;
    }
    None
}

fn webm_tracks_size(tracks: &[u8]) -> Option<(u32, u32)> {
    let mut at = 0usize;
    for _ in 0..256 {
        if at >= tracks.len() {
            return None;
        }
        let (id, after_id) = ebml_id(tracks, at)?;
        let (len, body_start) = ebml_size(tracks, after_id)?;
        let end = match len {
            Some(len) => usize::try_from(u64::try_from(body_start).ok()?.checked_add(len)?).ok()?.min(tracks.len()),
            None => tracks.len(),
        };
        if id == 0xae {
            if let Some(size) = webm_track_entry_size(tracks.get(body_start..end)?) {
                return Some(size);
            }
        }
        if end <= at {
            return None;
        }
        at = end;
    }
    None
}

fn webm_track_entry_size(entry: &[u8]) -> Option<(u32, u32)> {
    let mut at = 0usize;
    for _ in 0..256 {
        if at >= entry.len() {
            return None;
        }
        let (id, after_id) = ebml_id(entry, at)?;
        let (len, body_start) = ebml_size(entry, after_id)?;
        let end = match len {
            Some(len) => usize::try_from(u64::try_from(body_start).ok()?.checked_add(len)?).ok()?.min(entry.len()),
            None => entry.len(),
        };
        if id == 0xe0 {
            return webm_video_element_size(entry.get(body_start..end)?);
        }
        if end <= at {
            return None;
        }
        at = end;
    }
    None
}

fn webm_video_element_size(video: &[u8]) -> Option<(u32, u32)> {
    let mut width = None;
    let mut height = None;
    let mut at = 0usize;
    for _ in 0..256 {
        if at >= video.len() {
            break;
        }
        let (id, after_id) = ebml_id(video, at)?;
        let (len, body_start) = ebml_size(video, after_id)?;
        let end = match len {
            Some(len) => usize::try_from(u64::try_from(body_start).ok()?.checked_add(len)?).ok()?.min(video.len()),
            None => video.len(),
        };
        let body = video.get(body_start..end)?;
        if id == 0xb0 {
            width = ebml_uint(body);
        } else if id == 0xba {
            height = ebml_uint(body);
        }
        if end <= at {
            break;
        }
        at = end;
    }
    Some((width?, height?))
}

/// The drawing one line of `set`'s file gives, or what is wrong with the
/// line. A line is an icon's name, the width and height of its view box,
/// and its SVG body, separated by tabs: four fields, the width and height
/// numbers.
pub fn drawing_of_line<'a>(set: &'a str, line: &'a str) -> Result<Drawing<'a>, String> {
    let mut fields = line.splitn(4, '\t');
    let (Some(name), Some(width), Some(height), Some(body)) = (fields.next(), fields.next(), fields.next(), fields.next()) else {
        return Err(format!("a line of `{set}` without four fields: {line:?}"));
    };
    let size = |field: &str| field.parse::<f64>().map_err(|_| format!("`{set}:{name}` has a size that is no number: {field:?}"));
    Ok(Drawing { set, name, width: size(width)?, height: size(height)?, body })
}

/// Every drawing of `set`'s file `text`, as `nux check` hands a set to
/// the compiler: each line read by [`drawing_of_line`], in the order of
/// the file, and a line that is not a drawing left out.
pub fn drawings_of_set<'a>(set: &'a str, text: &'a str) -> impl Iterator<Item = Drawing<'a>> + 'a {
    text.lines().filter_map(move |line| drawing_of_line(set, line).ok())
}

/// The file a host keeps the whole of `set` in: the set's file as `nux
/// check` reads it, `lucide.tsv`.
pub fn set_file(set: &str) -> String {
    format!("{set}.tsv")
}

/// The file a host keeps the drawing of `set` named `name` in, among the
/// files the set is kept as ([`set_files`]): the set's drawings whose
/// names start with the same character, `lucide/x.tsv`. None for a name
/// that starts with no letter from `a` to `z` and no digit, which no such
/// file holds: a host reads its set whole.
pub fn shard_file(set: &str, name: &str) -> Option<String> {
    let first = name.chars().next().filter(|first| first.is_ascii_lowercase() || first.is_ascii_digit())?;
    Some(format!("{set}/{first}.tsv"))
}

/// The files `set` is kept as, from its file `text`, each as its path and
/// its text, in the order of the paths: the whole file ([`set_file`]) as
/// it is, and a file for each first character its drawings' names start
/// with ([`shard_file`]) holding their lines, unchanged and in the order
/// of the file. A line whose name has no such file is in the whole file
/// alone. So a host reads one small file for a name, and the whole set
/// only for a name its file does not hold ([`by_name`]).
pub fn set_files(set: &str, text: &str) -> Vec<(String, String)> {
    let mut files: Vec<(String, String)> = vec![(set_file(set), text.to_owned())];
    for line in text.lines() {
        let name = line.split('\t').next().unwrap_or_default();
        let Some(path) = shard_file(set, name) else { continue };
        match files.iter_mut().find(|(at, _)| *at == path) {
            Some((_, lines)) => {
                lines.push_str(line);
                lines.push('\n');
            }
            None => files.push((path, format!("{line}\n"))),
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files
}

/// The files to read for the drawings `named` names
/// ([`primer_compile::symbols_named`]): each one's file ([`shard_file`]),
/// each once, in order.
pub fn shards_of(named: &[(&str, String)]) -> Vec<String> {
    let mut paths: Vec<String> = named.iter().filter_map(|(set, name)| shard_file(set, name)).collect();
    paths.sort_unstable();
    paths.dedup();
    paths
}

/// The SHA-256 of the files the six sets `nux check` reads are kept as
/// ([`set_files`] of each), in lower-case hex ([`files_sha256`]). It
/// names the folder a host keeps them in ([`kept_at`]), so a host built
/// with other sets never reads these. `nux-cli`'s tests hold it to the
/// sets it embeds; when they change, it changes with them.
pub const SYMBOL_FILES_SHA256: &str = "dcdaa19580e97de66b3c9bd4d86cb31f266b801d52d3802e83ca904f071fa066";

/// Where a host keeps the file at `path` of the sets ([`set_files`]):
/// under a folder named by the files' digest ([`SYMBOL_FILES_SHA256`]),
/// `nux-symbols/<digest>/lucide/x.tsv`.
pub fn kept_at(path: &str) -> String {
    format!("nux-symbols/{SYMBOL_FILES_SHA256}/{path}")
}

/// The SHA-256 of `files`, each its path and its text, in lower-case
/// hex: over each file in the order given, its path, a NUL, its length in
/// bytes in decimal, a NUL, and its text.
pub fn files_sha256(files: &[(String, String)]) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    for (path, text) in files {
        hash.update(path.as_bytes());
        hash.update([0]);
        hash.update(text.len().to_string().as_bytes());
        hash.update([0]);
        hash.update(text.as_bytes());
    }
    hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The drawings a host hands in for a program, by the names its `symbol`s
/// write ([`by_name`]).
#[derive(Debug, Clone, PartialEq)]
pub struct ByName<'a> {
    /// Each drawing named that its file holds, of a set not in `whole`.
    pub drawings: Vec<Drawing<'a>>,
    /// The sets to hand in whole, each once, in order: each set with a
    /// name its file does not hold, or that no file holds. The compiler
    /// refuses such a name with the nearest name of the set handed in, so
    /// with the whole set handed in ([`set_file`], [`drawings_of_set`])
    /// the nearest is the one `nux check` offers.
    pub whole: Vec<&'static str>,
}

/// The drawings to hand in for the drawings `named` names
/// ([`primer_compile::symbols_named`]), from `shards`, the files of
/// [`shards_of`] a host read, each as its path and its text (a file it
/// has none of is left out). Handed in with every drawing of each set in
/// [`ByName::whole`], they give the compiler's answer with every drawing
/// of the six sets: what it builds, or what it refuses.
pub fn by_name<'a>(named: &[(&'static str, String)], shards: &[(&str, &'a str)]) -> ByName<'a> {
    let mut drawings: Vec<Drawing<'a>> = Vec::new();
    let mut whole: Vec<&'static str> = Vec::new();
    for &(set, ref name) in named {
        let text = shard_file(set, name).and_then(|path| shards.iter().find(|(at, _)| *at == path).map(|(_, text)| *text));
        let held = text.into_iter().flat_map(str::lines).filter(|line| line.strip_prefix(name.as_str()).is_some_and(|rest| rest.starts_with('\t')));
        let before = drawings.len();
        drawings.extend(held.filter_map(|line| drawing_of_line(set, line).ok()));
        if drawings.len() == before {
            whole.push(set);
        }
    }
    whole.sort_unstable();
    whole.dedup();
    drawings.retain(|drawing| !whole.contains(&drawing.set));
    ByName { drawings, whole }
}

/// What a host hands in to compile an Experience's folder.
#[derive(Debug, Clone, Copy)]
pub struct Folder<'a> {
    /// The root's file, by its path in the folder without [`SOURCE`]:
    /// [`ROOT`] unless the host names another.
    pub root: &'a str,
    /// What names the plan: [`header`] of the Experience's id.
    pub header: Header<'a>,
    /// Every source file, by its path in the folder with `/` between its
    /// parts and [`SOURCE`] kept, and its text.
    pub files: &'a [(&'a str, &'a str)],
    /// A row for every other file of the folder ([`asset_kind`]).
    pub assets: &'a [Asset<'a>],
    /// The drawings a `symbol` may name ([`drawing_of_line`]).
    pub drawings: &'a [Drawing<'a>],
}

/// What [`compile`] gives: what the compiler refused, or what it built.
#[derive(Debug, Clone)]
pub enum Compiled {
    Refused(Refused),
    Built(Built),
}

/// What a folder that compiles builds, everything written by one run of
/// the emitter ([`emit_for_host`]).
#[derive(Debug, Clone)]
pub struct Built {
    /// The plan, as bytes ([`encode_plan`]).
    pub plan: Vec<u8>,
    /// The server program, as bytes, when a send has steps.
    pub server: Option<Vec<u8>>,
    /// The files the views draw, each at its position among them, which
    /// is the id the views name it by ([`Scene::assets`]).
    pub scene_assets: Vec<SceneAsset>,
    /// Declared compilation specification (hook kind + geometry, or raw canvas)
    /// for each `.wgsl` shader path referenced in the compiled views.
    pub shader_specs: std::collections::BTreeMap<String, ShaderCompileSpec>,
    /// Shipped or external library specifiers imported by this build, sorted
    /// and deduplicated (e.g. `nux/graphics`, `nux/store`).
    pub libraries: Vec<String>,
    /// Client resources declared by the shipped built-in app library (`nux/app`),
    /// which hosts supply automatically rather than as app-defined
    /// `requiredClientResources`.
    pub builtin_client_resources: std::collections::BTreeSet<String>,
    /// Client entry events declared on the root component, sorted and
    /// deduplicated as `(host_event_name, declared_param_names)` preserving
    /// each `event client` declaration's parameter names and order.
    pub entry_events: Vec<(String, Vec<String>)>,
    /// Hosted web entry event name (`event web <name>`), if declared.
    pub web_entry_event: Option<String>,
    /// Deterministic, deduplicated, sorted capability identifiers statically
    /// derived from all production library externs and resources used by this
    /// folder (covering built-in `nux/*` capabilities and external `needs`
    /// clauses).
    pub required_capabilities: Vec<String>,
    /// Deterministic, deduplicated, sorted external-library host widget tag names
    /// instantiated in reachable production views (`tag <name> host="..."`).
    pub used_library_widgets: Vec<String>,
    /// Compiled bounded `export operation` descriptors and step programs
    /// (`nux.operations.v1`), empty when no operations are declared.
    pub exported_operations: primer_plan::CompiledOperations,
    /// Package or experience name from `Folder::header.experience`.
    pub name: String,
    /// Whether this Experience uses any Phase 1 haptic feature (`haptic`
    /// action statements, `keyframes` `haptic` tracks, `hapticPrepare`, or
    /// `device.supportsHaptics`), requiring PRMP v34 and native/web haptic support.
    pub has_haptics: bool,
    /// What the compiler warns about, which fails nothing.
    pub warnings: Warnings,
    /// The root's tests ([`test`]).
    pub tests: Vec<CompiledTest>,
    /// The name of each object of each component's scene.
    pub names: SceneNames,
    /// The editor's map: where each element the views draw is written
    /// ([`primer_compile::map`]). A host sends it to the editor alone, never
    /// to a device.
    pub map: Map,
    /// Publish-time media steps discovered by compiling the folder.
    pub media_steps: Vec<MediaStep>,
    /// Uncapped unused publish-time `nuxie/media` steps.
    pub unused_media_resources: Vec<UnusedMediaResource>,
    /// Uncapped unreferenced non-root components.
    pub unused_components: Vec<UnusedComponent>,
    /// Live vs dead inline `svg` counts and source byte totals.
    pub svg_metrics: SvgMetrics,
    /// Summary rows for `nux check`'s media list.
    pub media_summary: Vec<MediaSummaryRow>,
    /// Non-blocking structured advisories for independent server/operation reads (`#10`).
    pub server_read_advisories: Vec<ServerReadGroup>,
    /// Compiled recordings beside (never inside) the shipped plan.
    pub recordings: Vec<CompiledRecording>,
    /// The plan and the server program as they loaded, which the tests run
    /// on: `plan` and `server` are these, encoded.
    loaded: (Plan, Option<Plan>),
}

impl Built {
    /// The compiled, admitted client [`Plan`] ready for execution.
    pub fn loaded_plan(&self) -> &Plan {
        &self.loaded.0
    }

    /// The compiled, admitted server [`Plan`] when the folder emits server steps.
    pub fn loaded_server_plan(&self) -> Option<&Plan> {
        self.loaded.1.as_ref()
    }

    /// The events the program starts on, on the phone: the event of each
    /// entry of the plan that starts on the client on an event, in the
    /// plan's order of entries ([`primer_plan::Tables::starts`]).
    pub fn starts(&self) -> Vec<&str> {
        self.loaded.0.tables().starts().into_iter().filter(|start| start.place == Place::Client).map(|start| start.event).collect()
    }

    /// The name of every component the plan holds, in the plan's order of
    /// components: every component of the folder but the root, which draws
    /// nothing of its own.
    pub fn components(&self) -> Vec<&str> {
        let tables = self.loaded.0.tables();
        tables.components.iter().map(|row| tables.string(row.name).unwrap_or_default()).collect()
    }

    /// Each route of the plan and the name of the component an entry of it
    /// shows, in the plan's order of routes: the components a run shows as
    /// a page of their own. A plan with a router keeps its routes in its
    /// own table.
    pub fn pages(&self) -> Vec<(&str, &str)> {
        let tables = self.loaded.0.tables();
        let name = |component: primer_plan::ComponentId| {
            tables.components.get(primer_plan::RowId::index(component)).and_then(|row| tables.string(row.name)).unwrap_or_default()
        };
        let routes = tables.routes.iter().map(|row| (tables.string(row.name).unwrap_or_default(), name(row.component)));
        let stacked = tables.stack_routes.iter().map(|row| (tables.string(row.name).unwrap_or_default(), name(row.component)));
        routes.chain(stacked).collect()
    }

    /// Each route of the plan with its component name and rendering surface
    /// (`Default` or `Web`), in the plan's order of routes.
    pub fn page_surfaces(&self) -> Vec<(&str, &str, primer_plan::RouteSurface)> {
        let tables = self.loaded.0.tables();
        let name = |component: primer_plan::ComponentId| {
            tables.components.get(primer_plan::RowId::index(component)).and_then(|row| tables.string(row.name)).unwrap_or_default()
        };
        let routes = tables.routes.iter().map(|row| {
            (tables.string(row.name).unwrap_or_default(), name(row.component), primer_plan::RouteSurface::Default)
        });
        let stacked = tables.stack_routes.iter().map(|row| {
            (tables.string(row.name).unwrap_or_default(), name(row.component), row.surface)
        });
        routes.chain(stacked).collect()
    }

    /// Whether the compiled plan declares any `surface="web"` route or `event web` entry.
    pub fn has_web_surface(&self) -> bool {
        self.loaded.0.tables().has_web_surface()
    }

    /// Names of all `surface="web"` routes in route-table order.
    pub fn web_routes(&self) -> Vec<&str> {
        self.loaded.0.tables().web_routes()
    }

    /// Names of default-surface routes with outgoing transitions to `surface="web"` routes.
    pub fn native_to_web_transitions(&self) -> Vec<&str> {
        self.loaded.0.tables().native_to_web_transitions()
    }

    /// The path of each file of the folder the views draw, in the order
    /// [`publication`] stores them: the files a host reads for it.
    pub fn drawn_files(&self) -> Vec<&str> {
        self.scene_assets.iter().filter_map(publication::drawn_file).map(|(path, _)| path.as_str()).collect()
    }

    /// Every experiment declared by a `nuxie/experiments` `assigned(...)` read
    /// in the compiled plan, in read-row order.
    pub fn experiments(&self) -> Vec<PlanExperiment> {
        nux_machine::plan_experiments(&self.loaded.0)
    }

    /// Looks up a compiled recording by component name.
    pub fn recording(&self, component: &str) -> Option<&CompiledRecording> {
        self.recordings.iter().find(|recording| recording.component == component)
    }

    /// Lowers a named `take` from this build into a compiler-free
    /// [`primer_plan::take::TakeProgram`], kept strictly beside the shipped plan.
    pub fn take_program(&self, name: &str) -> Option<primer_plan::take::TakeProgram> {
        self.tests
            .iter()
            .find(|test| test.kind == TestKind::Take && test.name == name)
            .and_then(primer_compile::lower_take)
    }

    /// Returns the compiler-free [`primer_plan::recording::NuxRecording`]
    /// descriptor for the named recording component.
    pub fn nux_recording(&self, component: &str) -> Option<primer_plan::recording::NuxRecording> {
        self.recording(component).map(CompiledRecording::to_nux_recording)
    }

    /// Encodes the named compiled recording and this build's [`primer_plan::SceneNames`]
    /// into a standalone `.nuxrec` binary artifact bound to this build's plan.
    /// Recordings stay strictly beside (never inside) `plan.bin`.
    pub fn encode_recording(&self, component: &str) -> Option<Result<Vec<u8>, primer_plan::recording::RecordingError>> {
        let recording = self.nux_recording(component)?;
        Some(primer_plan::recording::encode(&recording, &self.names, &self.loaded.0))
    }

    /// The Experience's goal, if the compiled plan declares one
    /// ([`primer_plan::Tables::goal`]).
    pub fn goal(&self) -> Option<primer_plan::Goal<'_>> {
        self.loaded.0.tables().goal()
    }

    /// Every event count read by the compiled Experience plan (`count(...)`
    /// facts): keyed by event name, each mapped to its sorted, deduplicated
    /// positive window durations in milliseconds (empty for an unbounded
    /// `count(event)` only). Matches the `device_plans.counts` shape.
    pub fn counts(&self) -> std::collections::BTreeMap<String, Vec<i64>> {
        nux_machine::plan_counts(&self.loaded.0)
            .into_iter()
            .map(|(event, windows)| (event, windows.into_iter().collect()))
            .collect()
    }
}

/// The header every host compiles an Experience's folder with: the plan
/// named by the Experience's id, with no App and no version. Two plans are
/// told apart by their name, which their whole content makes; the App and
/// the version a publish makes are the publisher's to record beside the
/// plan, so a folder builds the same bytes for every App and every
/// version.
pub fn header(experience: &str) -> Header<'_> {
    Header { app: "", experience, version: 0 }
}

/// Checks `folder` and, when it checks clean, writes everything a host
/// stores or runs of it in one run ([`Built`]). A plan the compiler wrote
/// that its bytes cannot hold is the compiler's fault, given as one.
/// Publish, `nux build` and a clean save all build through it: the whole
/// folder compiles and checks clean, takes, previews, recordings and
/// `keyframes` blocks nothing plays included, or it is refused; those
/// never ship (Levi, 2026-12-08 07:41 and 07:42).
pub fn compile(folder: &Folder<'_>) -> Compiled {
    compile_with_media(folder, &[])
}

/// Like [`compile`], handing chosen generated media results to the compiler
/// beside the folder's files.
pub fn compile_with_media(folder: &Folder<'_>, media: &[ResolvedMedia<'_>]) -> Compiled {
    compile_with_media_and_packages(folder, media, ExternalPackages::default())
}

/// Options controlling [`compile_with_options`].
#[derive(Debug, Clone, Copy, Default)]
pub struct CompileOptions<'a> {
    pub media: &'a [ResolvedMedia<'a>],
    pub packages: ExternalPackages<'a>,
    /// Closed data-driven catalog specification governing standalone mode,
    /// library admission, capability enforcement, and trusted host escape hatches.
    pub catalog: CatalogSpec<'a>,
    /// Structural admission budget (`Mobile`, `Desktop`, `WorkspaceTool`).
    pub budget: AdmissionBudget,
    /// Trusted host-only escape hatches (`hatch=`, `data-*`, and `[modules]`).
    pub host_features: HostFeatures<'a>,
    /// Declared deployment targets from `nux.toml` `[app].targets`.
    pub targets: &'a [&'a str],
    /// Declared required capability allowlist from `nux.toml` `[capabilities].required`.
    pub declared_capabilities: Option<&'a [&'a str]>,
    /// When `Some(pkg_name)`, compiles the folder as a standalone `[lib]`
    /// package named `pkg_name` (no root component required; library
    /// declaration rules and package import semantics enforced; `preview`
    /// blocks typechecked and compiled).
    pub library_package: Option<&'a str>,
    /// Optional explicit `[exports]` map (`(subpath, target_path)`) for
    /// standalone `[lib]` compilation so self-imports resolve identically to
    /// consumer resolution (`None` = default root fallback; `Some(...)` =
    /// explicit `[exports]` table).
    pub library_exports: Option<&'a [(&'a str, &'a str)]>,
}

/// Like [`compile_with_media`], handing configured external `.pr` declaration
/// packages beside the folder's files ([`ExternalPackages`]).
pub fn compile_with_media_and_packages(
    folder: &Folder<'_>,
    media: &[ResolvedMedia<'_>],
    packages: ExternalPackages<'_>,
) -> Compiled {
    compile_with_options(
        folder,
        CompileOptions { media, packages, ..CompileOptions::default() },
    )
}

/// Reusable cache of validated, compiled multi-target RSTB v4 shader bytes keyed
/// by `(source_sha256_hex, ShaderCompileSpec)`.
///
/// Shared across full committed compilation ([`compile_with_options_and_shader_cache`]),
/// speculative preview compilation ([`compile_preview_with_media_and_packages`]), and
/// host payload serialization so unchanged `.wgsl` files are not recompiled on
/// unrelated `.pr` edits.
pub type CompiledShaderCache = std::collections::HashMap<(String, ShaderCompileSpec), Vec<u8>>;

/// Computes the lowercase hex SHA-256 digest used to key [`CompiledShaderCache`].
pub fn shader_source_sha256(source: &str) -> String {
    let mut sha256 = String::with_capacity(64);
    for byte in Sha256::digest(source.as_bytes()) {
        let _ = write!(sha256, "{byte:02x}");
    }
    sha256
}

/// Output of [`compile_preview`] and [`compile_preview_with_media_and_packages`]:
/// encoded plan bytes, loaded plan, scene assets, shader compile specs, and
/// editor map, skipping server bytecode, tests, recordings, warnings, and
/// unplayed-frame probing.
pub struct PreviewCompiled {
    pub plan: Vec<u8>,
    pub loaded: Plan,
    pub scene_assets: Vec<SceneAsset>,
    pub shader_specs: std::collections::BTreeMap<String, ShaderCompileSpec>,
    pub map: Map,
}

/// Compiles a standalone `[lib]` folder directly under package name
/// `package_name` (validating all library files under `[lib]` rules and package
/// import semantics and compiling all `preview` blocks without requiring a root
/// `[app]` component).
pub fn compile_library(
    folder: &Folder<'_>,
    package_name: &str,
    options: CompileOptions<'_>,
) -> Compiled {
    compile_with_options(
        folder,
        CompileOptions { library_package: Some(package_name), ..options },
    )
}

/// Like [`compile`], with explicit [`CompileOptions`] (resolved media, external
/// `.pr` declaration packages, standalone platform gate, and app profile).
pub fn compile_with_options(folder: &Folder<'_>, options: CompileOptions<'_>) -> Compiled {
    compile_with_options_inner(folder, options, None).0
}

/// Like [`compile_with_options`], also returning the checked [`primer_compile::checked::Checked`]
/// program when checking succeeds so callers (such as `nux check --full --against`)
/// can compute semantic diffs without compiling the target folder twice.
pub fn compile_with_options_and_checked(
    folder: &Folder<'_>,
    options: CompileOptions<'_>,
) -> (Compiled, Option<primer_compile::checked::Checked>) {
    compile_with_options_inner(folder, options, None)
}

/// Like [`compile_with_options`], reusing `shader_cache` across shader validation
/// passes so unchanged `.wgsl` files with matching [`ShaderCompileSpec`] skip
/// redundant multi-target Naga compilation.
pub fn compile_with_options_and_shader_cache(
    folder: &Folder<'_>,
    options: CompileOptions<'_>,
    shader_cache: &mut CompiledShaderCache,
) -> Compiled {
    compile_with_options_inner(folder, options, Some(shader_cache)).0
}

fn compile_with_options_inner(
    folder: &Folder<'_>,
    options: CompileOptions<'_>,
    shader_cache: Option<&mut CompiledShaderCache>,
) -> (Compiled, Option<primer_compile::checked::Checked>) {
    let program = match check_with_options(
        folder.files,
        CheckOptions {
            assets: folder.assets,
            drawings: folder.drawings,
            media: options.media,
            external: options.packages,
            catalog: options.catalog,
            budget: options.budget,
            host_features: options.host_features,
            targets: options.targets,
            declared_capabilities: options.declared_capabilities,
            library_package: options.library_package,
            library_exports: options.library_exports,
            ..CheckOptions::default()
        },
        folder.root,
    ) {
        Ok(program) => program,
        Err(refused) => return (Compiled::Refused(refused), None),
    };
    let compiled = finish_compile(folder, &program, shader_cache);
    (compiled, Some(program))
}

/// Compiles `folder` for speculative preview rendering with resolved media,
/// external `.pr` declaration packages, explicit [`CheckOptions`] (forcing
/// `verify_edits: false`), and a reusable [`CompiledShaderCache`].
///
/// Uses [`primer_compile::emit_preview`] + [`primer_plan::encode_plan`] so
/// server bytecode, tests, recordings, warnings, and unplayed-frame probing are
/// skipped while producing byte-for-byte identical `plan` bytes and
/// `map.components` to [`compile_with_media_and_packages`].
pub fn compile_preview_with_media_and_packages(
    folder: &Folder<'_>,
    media: &[ResolvedMedia<'_>],
    packages: ExternalPackages<'_>,
    options: CheckOptions<'_>,
    shader_cache: &mut CompiledShaderCache,
) -> Result<PreviewCompiled, Refused> {
    let program = check_with_options(
        folder.files,
        CheckOptions {
            assets: folder.assets,
            drawings: folder.drawings,
            media,
            external: packages,
            verify_edits: false,
            ..options
        },
        folder.root,
    )?;
    let shader_specs = collect_shader_specs(&program);
    if let Some(refused) = validate_shaders(folder.files, &shader_specs, Some(shader_cache)) {
        return Err(refused);
    }
    let built = emit_preview(&program, folder.files, &folder.header)?;
    let plan = match encode_plan(built.plan.tables()) {
        Ok(bytes) => bytes,
        Err(error) => {
            return Err(fault(format!(
                "the preview plan cannot be written as bytes: {error}"
            )));
        }
    };
    Ok(PreviewCompiled {
        plan,
        loaded: built.plan,
        scene_assets: built.scene_assets,
        shader_specs,
        map: built.map,
    })
}

/// Standalone convenience wrapper around [`compile_preview_with_media_and_packages`],
/// forwarding `options.media` and `options.external`.
pub fn compile_preview(
    folder: &Folder<'_>,
    options: CheckOptions<'_>,
    shader_cache: &mut CompiledShaderCache,
) -> Result<PreviewCompiled, Refused> {
    compile_preview_with_media_and_packages(
        folder,
        options.media,
        options.external,
        options,
        shader_cache,
    )
}

fn finish_compile(
    folder: &Folder<'_>,
    program: &Checked,
    shader_cache: Option<&mut CompiledShaderCache>,
) -> Compiled {
    let shader_specs = collect_shader_specs(program);
    if let Some(refused) = validate_shaders(folder.files, &shader_specs, shader_cache) {
        return Compiled::Refused(refused);
    }
    let host = match emit_for_host(program, folder.files, &folder.header) {
        Ok(host) => host,
        Err(refused) => return Compiled::Refused(refused),
    };
    let (plan, server) = match encoded(&host.plan, host.server.as_ref()) {
        Ok(encoded) => encoded,
        Err(error) => return Compiled::Refused(fault(format!("the plan cannot be written as bytes: {error}"))),
    };
    let mut libraries: Vec<String> = program
        .files
        .iter()
        .filter(|file| file.is_library() && file.path.as_str() != "nux/built_in")
        .map(|file| file.path.clone())
        .collect();
    libraries.sort_unstable();
    libraries.dedup();
    let mut builtin_client_resources = std::collections::BTreeSet::new();
    for resource in &program.resources {
        if let Some(file) = program.files.get(resource.file.0)
            && file.shipped
            && file.path.as_str() == "nux/app"
        {
            builtin_client_resources.insert(resource.name.text.clone());
        }
    }
    let entry_events: Vec<(String, Vec<String>)> = program
        .components
        .get(program.root.0)
        .map(|root| {
            let mut entries = std::collections::BTreeSet::new();
            for hearing in &root.hearings {
                if !hearing.navigate && hearing.side == primer_compile::syntax::Side::Client {
                    let params: Vec<String> = hearing
                        .values
                        .iter()
                        .map(|field| field.name.text.clone())
                        .collect();
                    entries.insert((hearing.host.clone(), params));
                }
            }
            entries.into_iter().collect()
        })
        .unwrap_or_default();
    let web_entry_event = host.plan.tables().web_entry_event().map(str::to_owned);
    let has_haptics = host.plan.tables().uses_haptics() || primer_compile::checked_uses_haptics(&program);
    Compiled::Built(Built {
        plan,
        server,
        scene_assets: host.scene.assets,
        shader_specs,
        libraries,
        builtin_client_resources,
        entry_events,
        web_entry_event,
        required_capabilities: program.required_capabilities.clone(),
        used_library_widgets: program.used_library_widgets.clone(),
        exported_operations: program.compiled_operations.clone(),
        name: folder.header.experience.to_owned(),
        has_haptics,
        warnings: host.warnings,
        tests: host.tests,
        names: host.names,
        map: host.map,
        media_steps: host.media_steps,
        unused_media_resources: host.unused_media_resources,
        unused_components: host.unused_components,
        svg_metrics: host.svg_metrics,
        media_summary: host.media_summary,
        server_read_advisories: host.server_read_advisories,
        recordings: host.recordings,
        loaded: (host.plan, host.server),
    })
}

/// Parses a `wgsl:{line}:{col}: ...` header emitted by
/// `scripted-resource-compiler` back into a Primer source [`Span`], falling
/// back to the start of the file when no authored location is attached.
fn parse_wgsl_error_span(source: &str, error: &str) -> primer_compile::syntax::Span {
    use primer_compile::syntax::{Pos, Span};
    if let Some(rest) = error.strip_prefix("wgsl:")
        && let Some((line_s, rest)) = rest.split_once(':')
        && let Some((col_s, _)) = rest.split_once(':')
        && let (Ok(line), Ok(col)) = (line_s.parse::<u32>(), col_s.parse::<u32>())
        && line >= 1
        && col >= 1
    {
        let end_col = usize::try_from(line.saturating_sub(1))
            .ok()
            .and_then(|idx| source.lines().nth(idx))
            .map(|l| u32::try_from(l.chars().count().saturating_add(1)).unwrap_or(u32::MAX))
            .unwrap_or(col)
            .max(col);
        return Span::new(Pos::new(line, col), Pos::new(line, end_col));
    }
    Span::new(Pos::new(1, 1), Pos::new(1, 1))
}

/// Validates every declarative `.wgsl` hook shader (`shader`, `shader-effect`,
/// `shader-paint`) present in `files` against its declared hook kind & geometry
/// using the full Naga multi-target shader compiler (`scripted-resource-compiler`),
/// so WGSL syntax, type, stage-interface, and backend compilation errors fail
/// `primer check` and `compile` immediately rather than only at publication time.
fn validate_shaders(
    files: &[(&str, &str)],
    shader_specs: &std::collections::BTreeMap<String, ShaderCompileSpec>,
    mut shader_cache: Option<&mut CompiledShaderCache>,
) -> Option<Refused> {
    let mut refusals = Vec::new();
    for (path, spec) in shader_specs {
        let ShaderCompileSpec::Hook { hook_kind, geometry } = *spec else {
            continue;
        };
        let Some((_, source)) = files.iter().find(|(file_path, _)| *file_path == path.as_str()) else {
            continue;
        };
        let cache_key = shader_cache
            .as_ref()
            .map(|_| (shader_source_sha256(source), *spec));
        if let (Some(cache), Some(key)) = (shader_cache.as_deref(), cache_key.as_ref())
            && cache.contains_key(key)
        {
            continue;
        }
        match compile_hook_shader_asset(source, hook_kind, geometry) {
            Ok(compiled_bytes) => {
                if let (Some(cache), Some(key)) = (shader_cache.as_deref_mut(), cache_key) {
                    cache.insert(key, compiled_bytes);
                }
            }
            Err(error) => {
                let at = parse_wgsl_error_span(source, &error);
                refusals.push(primer_compile::refusals::Refusal {
                    id: "canvas.script_kind",
                    file: path.clone(),
                    at,
                    message: format!("WGSL shader `{path}` failed to compile: {error}"),
                    write: None,
                    fix: "Fix the WGSL syntax, types, bindings, or hook entry point so the shader compiles cleanly.".to_owned(),
                    also: Vec::new(),
                    repeats: 0,
                    written: None,
                    path: Vec::new(),
                    ways: 1,
                });
            }
        }
    }
    (!refusals.is_empty()).then_some(Refused {
        refusals,
        faults: Vec::new(),
        more: 0,
        stage: Stage::Checking,
        ran_out: false,
    })
}

/// Collect the declared compilation specification (hook kind + geometry, or raw
/// canvas) for every `.wgsl` shader referenced across `program`'s checked views.
fn collect_shader_specs(program: &Checked) -> std::collections::BTreeMap<String, ShaderCompileSpec> {
    use primer_compile::checked::{ShaderGeometry, ViewNode};
    use scripted_resource_compiler::{ShaderGeometryKind, ShaderHookKind};

    fn geom_kind(g: &ShaderGeometry) -> ShaderGeometryKind {
        match g {
            ShaderGeometry::Quad => ShaderGeometryKind::Quad,
            ShaderGeometry::Grid { .. } => ShaderGeometryKind::Grid,
            ShaderGeometry::Custom { .. } => ShaderGeometryKind::Custom,
        }
    }

    fn walk_nodes(
        nodes: &[ViewNode],
        out: &mut std::collections::BTreeMap<String, ShaderCompileSpec>,
    ) {
        for node in nodes {
            match node {
                ViewNode::Element(el) => {
                    if let Some(canvas) = &el.canvas {
                        for shader_path in canvas.shaders.iter() {
                            out.entry(shader_path.clone())
                                .or_insert(ShaderCompileSpec::RawCanvas);
                        }
                    }
                    if let Some(shader) = &el.shader {
                        out.insert(
                            shader.path.clone(),
                            ShaderCompileSpec::Hook {
                                hook_kind: ShaderHookKind::Surface,
                                geometry: geom_kind(&shader.geometry),
                            },
                        );
                    }
                    for effect in &el.shader_effects {
                        out.insert(
                            effect.path.clone(),
                            ShaderCompileSpec::Hook {
                                hook_kind: ShaderHookKind::LayerEffect,
                                geometry: geom_kind(&effect.geometry),
                            },
                        );
                    }
                    if let Some(paint) = &el.shader_paint {
                        out.insert(
                            paint.path.clone(),
                            ShaderCompileSpec::Hook {
                                hook_kind: ShaderHookKind::Paint,
                                geometry: ShaderGeometryKind::Quad,
                            },
                        );
                    }
                    if let Some(scene3d) = &el.scene3d {
                        for mat_path in scene3d.materials.iter() {
                            out.insert(
                                mat_path.clone(),
                                ShaderCompileSpec::Hook {
                                    hook_kind: ShaderHookKind::Material3d,
                                    geometry: ShaderGeometryKind::Quad,
                                },
                            );
                        }
                        for input in &scene3d.inputs {
                            if let primer_compile::checked::Scene3dInputValue::Material3d(mat_path) =
                                &input.value
                            {
                                out.insert(
                                    mat_path.clone(),
                                    ShaderCompileSpec::Hook {
                                        hook_kind: ShaderHookKind::Material3d,
                                        geometry: ShaderGeometryKind::Quad,
                                    },
                                );
                            }
                        }
                    }
                    walk_nodes(&el.children, out);
                }
                ViewNode::Use(u) => {
                    walk_nodes(&u.children, out);
                    for sf in &u.named_slots {
                        walk_nodes(&sf.nodes, out);
                    }
                }
                ViewNode::If { then, otherwise, .. } => {
                    walk_nodes(std::slice::from_ref(then.as_ref()), out);
                    if let Some(other) = otherwise {
                        walk_nodes(std::slice::from_ref(other.as_ref()), out);
                    }
                }
                ViewNode::Match { cases, .. } => {
                    for case in cases {
                        walk_nodes(std::slice::from_ref(case.shows.as_ref()), out);
                    }
                }
                ViewNode::For(f) => {
                    walk_nodes(&f.body, out);
                    walk_nodes(&f.row.children, out);
                    for sf in &f.row.named_slots {
                        walk_nodes(&sf.nodes, out);
                    }
                }
                ViewNode::Children { fallback, .. } => {
                    walk_nodes(fallback, out);
                }
            }
        }
    }

    let mut out = std::collections::BTreeMap::new();
    for component in &program.components {
        walk_nodes(&component.view, &mut out);
    }
    out
}

/// Checks `folder` with `media` and returns only its discovered publish-time
/// media steps, without emitting plan or views bytes.
pub fn discover_media(folder: &Folder<'_>, media: &[ResolvedMedia<'_>]) -> Result<Vec<MediaStep>, Refused> {
    check_in_with_media(folder.files, folder.assets, folder.drawings, media, folder.root).map(|program| program.media_steps)
}

/// The plan and the server program, as bytes.
fn encoded(plan: &Plan, server: Option<&Plan>) -> Result<(Vec<u8>, Option<Vec<u8>>), BytesError> {
    Ok((encode_plan(plan.tables())?, server.map(|server| encode_plan(server.tables())).transpose()?))
}

/// A fault of the compiler's own, met as the plan of a program that
/// checked clean was written.
fn fault(detail: String) -> Refused {
    Refused { refusals: Vec::new(), faults: vec![Fault { detail, place: None }], more: 0, stage: Stage::Writing, ran_out: false }
}

/// A line of a test as the author wrote it: the file it is written in,
/// the line's number and its text, trimmed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Written {
    pub file: String,
    pub line: u32,
    pub source: String,
}

impl Written {
    /// The line `span` starts on, in `main`, the text of the file `file`.
    pub fn at(file: &str, main: &str, span: Span) -> Written {
        let source = span
            .start
            .line
            .checked_sub(1)
            .and_then(|at| main.lines().nth(at as usize))
            .unwrap_or("")
            .trim()
            .to_owned();
        Written { file: file.to_owned(), line: span.start.line, source }
    }
}

impl fmt::Display for Written {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}  {}", self.file, self.line, self.source)
    }
}

/// A step that needs a screen to mean anything and was therefore not
/// proved by a headless runner (`scroll`, `flick`, `drag`, `pull sheet`,
/// `swipe` up/down, or `from=`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NeedsScreen {
    /// Short name of the step or word (`"scroll"`, `"flick"`, `"drag"`,
    /// `"pull sheet"`, `"swipe"`, or `"from="`).
    pub step: &'static str,
    /// 1-based line number in the file where the step is written.
    pub line: u32,
}

/// A compiled test or take that failed at a step: the Experience and the test,
/// where the step is written, what it expected, what was found (as lines), and
/// optionally which device the step acted on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestFailure {
    /// The label the caller gave: the Experience.
    pub experience: String,
    pub test: String,
    /// The step's line, or the `test` line for the world it starts in.
    pub at: Written,
    pub expected: String,
    pub found: Vec<String>,
    /// In a multi-device test, the device the step acted on; otherwise `None`.
    pub on: Option<String>,
}

impl fmt::Display for TestFailure {
    /// The one text of a failure: the Experience and the test, the line as
    /// written, then what was expected and what was found, and last, in a
    /// test with an `on` line, the device the step acted on.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "{}: {}", self.experience, self.test)?;
        writeln!(f, "{}", self.at)?;
        write!(f, "  expected  {}", self.expected)?;
        for (at, line) in self.found.iter().enumerate() {
            let lead = if at == 0 { "found     " } else { "          " };
            write!(f, "\n  {lead}{line}")?;
        }
        if let Some(device) = &self.on {
            write!(f, "\n  on {device}")?;
        }
        Ok(())
    }
}

/// A scalar reactive property value observed on a named element at the end of a passing test.
#[derive(Debug, Clone, PartialEq)]
pub enum TestedValue {
    Number(f64),
    Bool(bool),
    Text(String),
    Null,
}

impl TestedValue {
    pub fn from_plan(value: &primer_plan::Value) -> Option<Self> {
        match value {
            primer_plan::Value::Number(number) => {
                let n = number.get();
                n.is_finite().then_some(Self::Number(n))
            }
            primer_plan::Value::Bool(flag) => Some(Self::Bool(*flag)),
            primer_plan::Value::Text(text) => Some(Self::Text(text.clone())),
            primer_plan::Value::None => Some(Self::Null),
            primer_plan::Value::Some(inner) => Self::from_plan(inner),
            primer_plan::Value::Duration(ms) | primer_plan::Value::Moment(ms) => Some(Self::Number(*ms as f64)),
            primer_plan::Value::Record(_) | primer_plan::Value::List(_) => None,
        }
    }
}

/// One live property value observed on a named element of a mounted component
/// instance at the end of a passing test.
#[derive(Debug, Clone, PartialEq)]
pub struct TestedProperty {
    pub path: String,
    pub component: String,
    pub object: String,
    pub key: String,
    pub value: TestedValue,
}

/// One test or take as it ran: its name, its kind, its failure (if it
/// failed), and any steps that needed a screen to mean anything.
#[derive(Debug, Clone, PartialEq)]
pub struct Tested {
    pub name: String,
    /// `component`, a test that plays a person, `take`, a take that plays
    /// a person, or `call`, a test that starts with `call`.
    pub kind: &'static str,
    pub file: String,
    pub failure: Option<TestFailure>,
    pub needs_screen: Vec<NeedsScreen>,
    pub properties: Vec<TestedProperty>,
}

/// Runs every compiled test and take of a [`Built`] folder.
///
/// Open-core standalone hosts inject `nux-standalone-harness::StandaloneTestRunner`;
/// Nuxie Cloud hosts inject `nux-machine-harness::HarnessTestRunner`.
pub trait TestRunner {
    fn run(&self, built: &Built, files: &[(&str, &str)], label: &str, collect_properties: bool) -> Vec<Tested>;
}

/// Runs every test and take of `built` through `runner`, in order.
pub fn test_with_runner(built: &Built, files: &[(&str, &str)], label: &str, runner: &dyn TestRunner) -> Vec<Tested> {
    runner.run(built, files, label, false)
}

/// Like [`test_with_runner`], additionally snapshotting live element properties
/// on mounted instances of the top presented screen at the end of each passing
/// component/take test (used by `nux check --json`).
pub fn test_with_properties_and_runner(built: &Built, files: &[(&str, &str)], label: &str, runner: &dyn TestRunner) -> Vec<Tested> {
    runner.run(built, files, label, true)
}

/// Whether every test passed.
pub fn passed(tested: &[Tested]) -> bool {
    tested.iter().all(|test| test.failure.is_none())
}

#[cfg(test)]
mod operation_roundtrip_tests {
    use std::collections::BTreeMap;

    use nux_machine::{OpValue, OperationMachine, OperationOutcome};
    use primer_plan::OperationLimits;

    use super::*;

    fn op_obj(pairs: Vec<(&str, OpValue)>) -> OpValue {
        let mut map = BTreeMap::new();
        for (k, v) in pairs {
            map.insert(k.to_owned(), v);
        }
        OpValue::Object(map)
    }

    #[test]
    fn compiles_exported_operation_and_executes_in_nux_machine() {
        let ext_modules = [
            (
                "acme/drafts",
                r#"shape Scope
  mode: enum<"live", "draft">
  draft_head: number

resource scope: Scope  needs drafts.read
"#,
            ),
            (
                "acme/experiments",
                r#"shape Variant
  id: string
  percentage: number
  is_holdout: boolean

shape ExperimentDetail
  id: string
  variants: Variant[]

source get(head: number, id: string): option<ExperimentDetail>  needs experiments.read
"#,
            ),
        ];
        let main_src = r#"use scope from "acme/drafts"
use Variant, ExperimentDetail, get from "acme/experiments"

shape Summary
  found: boolean
  total: number
  holdouts: number
  first_id: option<string>

export operation summarize(experiment_id: string): Summary
  needs drafts.read, experiments.read
  let detail = get(head=scope.draft_head, id=experiment_id)
  match detail
    case none
      Summary(found=false, total=0, holdouts=0, first_id=none)
    case some(item)
      let sorted = sort_by(item.variants, v => v.id, "asc")
      let total = round(sum(sorted, v => v.percentage), 2)
      let holdouts = length(filter(sorted, v => v.is_holdout))
      Summary(found=true, total=total, holdouts=holdouts, first_id=some(item.id))

event client started()

component App
  on started
    done
  action done
    exit
"#;
        let files = [("main.pr", main_src)];
        let folder = Folder {
            root: ROOT,
            header: header("roundtrip-tool"),
            files: &files,
            assets: &[],
            drawings: &[],
        };
        let declared = ["drafts.read", "experiments.read"];
        let compiled = compile_with_options(
            &folder,
            CompileOptions {
                packages: ExternalPackages {
                    prefixes: &["acme/drafts", "acme/experiments"],
                    modules: &ext_modules,
                    ..ExternalPackages::default()
                },
                catalog: CatalogSpec::SANDBOXED,
                budget: AdmissionBudget::WorkspaceTool,
                declared_capabilities: Some(&declared),
                ..CompileOptions::default()
            },
        );
        let Built { exported_operations, .. } = match compiled {
            Compiled::Built(built) => built,
            Compiled::Refused(refused) => panic!("expected clean compile, got: {}", refused.text(&files)),
        };
        assert_eq!(exported_operations.len(), 1);
        let program = exported_operations.programs.first().expect("program");
        let mut vars = BTreeMap::new();
        vars.insert(
            "scope".to_owned(),
            op_obj(vec![
                ("mode", OpValue::String("draft".to_owned())),
                ("draft_head", OpValue::Number(7.0)),
            ]),
        );
        let input = op_obj(vec![("experiment_id", OpValue::String("expt_42".to_owned()))]);
        let yielded = OperationMachine::start(program, input, vars, OperationLimits::default());
        let (call, machine) = match yielded {
            OperationOutcome::YieldCall { call, machine } => (call, machine),
            other => panic!("expected YieldCall, got {other:?}"),
        };
        assert_eq!(call.library, "acme/experiments");
        assert_eq!(call.name, "get");
        assert_eq!(
            call.args,
            vec![OpValue::Number(7.0), OpValue::String("expt_42".to_owned())]
        );
        let host_reply = op_obj(vec![
            ("id", OpValue::String("expt_42".to_owned())),
            (
                "variants",
                OpValue::Array(vec![
                    op_obj(vec![
                        ("id", OpValue::String("v_b".to_owned())),
                        ("percentage", OpValue::Number(60.0)),
                        ("is_holdout", OpValue::Bool(false)),
                    ]),
                    op_obj(vec![
                        ("id", OpValue::String("v_a".to_owned())),
                        ("percentage", OpValue::Number(40.0)),
                        ("is_holdout", OpValue::Bool(true)),
                    ]),
                ]),
            ),
        ]);
        let finished = machine.resume(host_reply);
        match finished {
            OperationOutcome::Returned { canonical_json, .. } => {
                assert_eq!(
                    canonical_json,
                    "{\"first_id\":\"expt_42\",\"found\":true,\"holdouts\":1,\"total\":100}"
                );
            }
            other => panic!("expected Returned, got {other:?}"),
        }
    }

    #[test]
    fn operation_compiler_enforces_ir_bounds_item_capture_nullable_enum_schema_cap_and_case_else() {
        let compile_main = |main_src: &str| {
            let files = [("main.pr", main_src)];
            let folder = Folder {
                root: ROOT,
                header: header("ops-guards"),
                files: &files,
                assets: &[],
                drawings: &[],
            };
            compile_with_options(
                &folder,
                CompileOptions {
                    catalog: CatalogSpec::SANDBOXED,
                    budget: AdmissionBudget::WorkspaceTool,
                    ..CompileOptions::default()
                },
            )
        };

        // 1. Optional enum output schema includes `null` alongside enum members.
        let opt_enum_src = r#"shape Out
  choice: option<enum<"a", "b">>

export operation echo(c: option<enum<"a", "b">>): Out
  Out(choice=c)

event client started()
component App
  on started
    done
  action done
    exit
"#;
        match compile_main(opt_enum_src) {
            Compiled::Built(built) => {
                let desc = &built.exported_operations.descriptors[0];
                assert!(
                    desc.input_schema_json.contains("\"enum\":[\"a\",\"b\",null]"),
                    "input schema must include null in optional enum: {}",
                    desc.input_schema_json
                );
                assert!(
                    desc.output_schema_json.contains("\"enum\":[\"a\",\"b\",null]"),
                    "output schema must include null in optional enum: {}",
                    desc.output_schema_json
                );
            }
            Compiled::Refused(r) => panic!("expected clean compile, got: {}", r.text(&[("main.pr", opt_enum_src)])),
        }

        // 2. Exponential nested `abs` must fail closed before blowing up operations.json.
        let nested_abs_src = r#"shape Out
  v: number

export operation explode(x: number): Out
  Out(v=abs(abs(abs(abs(abs(abs(abs(abs(x)))))))))

event client started()
component App
  on started
    done
  action done
    exit
"#;
        match compile_main(nested_abs_src) {
            Compiled::Refused(r) => {
                let text = r.text(&[("main.pr", nested_abs_src)]);
                assert!(text.contains("operation.body"), "expected operation.body, got:\n{text}");
            }
            Compiled::Built(_) => panic!("deeply nested abs must be refused by IR node/depth cap"),
        }

        // 3. Helper function capturing outer `map` item inside nested `filter` must be refused.
        let capture_src = r#"shape Row
  count: number

shape Out
  rows: Row[]

fn smaller(xs: number[], cutoff: number): number = length(filter(xs, x => x < cutoff))

export operation bad_capture(xs: number[]): Out
  Out(rows=map(xs, n => Row(count=smaller(xs=xs, cutoff=n))))

event client started()
component App
  on started
    done
  action done
    exit
"#;
        match compile_main(capture_src) {
            Compiled::Refused(r) => {
                let text = r.text(&[("main.pr", capture_src)]);
                assert!(text.contains("operation.body"), "expected operation.body, got:\n{text}");
            }
            Compiled::Built(_) => panic!("outer item capture into nested collection must be refused"),
        }

        // 4. Enum `case else` followed by another case must be refused.
        let case_after_else_src = r#"shape Out
  label: string

export operation classify(k: enum<"a", "b">): Out
  match k
    case else
      Out(label="other")
    case "a"
      Out(label="a")

event client started()
component App
  on started
    done
  action done
    exit
"#;
        match compile_main(case_after_else_src) {
            Compiled::Refused(r) => {
                let text = r.text(&[("main.pr", case_after_else_src)]);
                assert!(text.contains("match.enum_wildcard"), "expected match.enum_wildcard, got:\n{text}");
            }
            Compiled::Built(_) => panic!("case after case else must be refused"),
        }

        // 5. Oversized shape schema (> 64 KiB) must be refused during compilation.
        let huge_schema_src = r#"shape L0
  a: string
  b: string
  c: string
  d: string

shape L1
  a: L0
  b: L0
  c: L0
  d: L0

shape L2
  a: L1
  b: L1
  c: L1
  d: L1

shape L3
  a: L2
  b: L2
  c: L2
  d: L2

shape L4
  a: L3
  b: L3
  c: L3
  d: L3

shape L5
  a: L4
  b: L4
  c: L4
  d: L4

export operation huge(x: L5): L5
  x

event client started()
component App
  on started
    done
  action done
    exit
"#;
        match compile_main(huge_schema_src) {
            Compiled::Refused(r) => {
                let text = r.text(&[("main.pr", huge_schema_src)]);
                assert!(
                    text.contains("operation.declaration") && text.contains("maximum"),
                    "expected schema size/node refusal, got:\n{text}"
                );
            }
            Compiled::Built(_) => panic!("oversized schema must be refused at compile time"),
        }

        // 6. Duplicating a large string literal across many list elements via helper fn
        // must fail the IR byte cap during compilation.
        let big_str = "A".repeat(4_096);
        let repeat_80 = (0..80).map(|_| "s").collect::<Vec<_>>().join(", ");
        let dup_lit_src = format!(
            r#"shape Out
  xs: string[]

fn repeat(s: string): string[] = [{repeat_80}]

export operation bloat(): Out
  Out(xs=repeat(s="{big_str}"))

event client started()
component App
  on started
    done
  action done
    exit
"#
        );
        match compile_main(&dup_lit_src) {
            Compiled::Refused(r) => {
                let text = r.text(&[("main.pr", &dup_lit_src)]);
                assert!(text.contains("operation.body"), "expected IR byte cap refusal, got:\n{text}");
            }
            Compiled::Built(_) => panic!("literal duplication past 256 KiB IR cap must be refused"),
        }

        // 7. Passing a closed `length(filter(xs, x => x > 0))` into a helper that filters another
        // list must NOT be falsely rejected as an outer-item capture.
        let closed_filter_src = r#"shape Out
  count: number

fn below(ys: number[], cutoff: number): number = length(filter(ys, y => y < cutoff))

export operation ok_closed(xs: number[], ys: number[]): Out
  Out(count=below(ys=ys, cutoff=length(filter(xs, x => x > 0))))

event client started()
component App
  on started
    done
  action done
    exit
"#;
        match compile_main(closed_filter_src) {
            Compiled::Built(built) => {
                let prog = &built.exported_operations.programs[0];
                let input = op_obj(vec![
                    (
                        "xs",
                        OpValue::Array(vec![OpValue::Number(1.0), OpValue::Number(2.0), OpValue::Number(-1.0)]),
                    ),
                    (
                        "ys",
                        OpValue::Array(vec![OpValue::Number(0.0), OpValue::Number(1.0), OpValue::Number(5.0)]),
                    ),
                ]);
                match OperationMachine::start(prog, input, BTreeMap::new(), OperationLimits::default()) {
                    OperationOutcome::Returned { canonical_json, .. } => {
                        assert_eq!(canonical_json, "{\"count\":2}");
                    }
                    other => panic!("expected Returned, got {other:?}"),
                }
            }
            Compiled::Refused(r) => {
                panic!("closed filter arg must compile, got:\n{}", r.text(&[("main.pr", closed_filter_src)]));
            }
        }

        // 8. Exhaustive 18-member enum match lowers flat (depth 1) and runs cleanly in OperationMachine.
        let members = (0..18).map(|i| format!("\"m{i}\"")).collect::<Vec<_>>().join(", ");
        let cases = (0..18)
            .map(|i| format!("    case \"m{i}\"\n      Out(idx={i})"))
            .collect::<Vec<_>>()
            .join("\n");
        let enum18_src = format!(
            r#"shape Out
  idx: number

export operation map_enum(k: enum<{members}>): Out
  match k
{cases}

event client started()
component App
  on started
    done
  action done
    exit
"#
        );
        match compile_main(&enum18_src) {
            Compiled::Built(built) => {
                let prog = &built.exported_operations.programs[0];
                let input = op_obj(vec![("k", OpValue::String("m17".to_owned()))]);
                match OperationMachine::start(prog, input, BTreeMap::new(), OperationLimits::default()) {
                    OperationOutcome::Returned { canonical_json, .. } => {
                        assert_eq!(canonical_json, "{\"idx\":17}");
                    }
                    other => panic!("expected Returned, got {other:?}"),
                }
            }
            Compiled::Refused(r) => {
                panic!("18-member enum match must compile flat, got:\n{}", r.text(&[("main.pr", &enum18_src)]));
            }
        }

        // 9. 129-item array literal, `toString` field, and 65-char parameter must all be refused at compile time.
        let list_129 = (0..129).map(|i| i.to_string()).collect::<Vec<_>>().join(", ");
        let arr129_src = format!(
            r#"shape Out
  xs: number[]

export operation big_lit(): Out
  Out(xs=[{list_129}])

event client started()
component App
  on started
    done
  action done
    exit
"#
        );
        assert!(matches!(compile_main(&arr129_src), Compiled::Refused(_)));

        let to_string_src = r#"shape Out
  toString: string

export operation bad_field(): Out
  Out(toString="x")

event client started()
component App
  on started
    done
  action done
    exit
"#;
        assert!(matches!(compile_main(to_string_src), Compiled::Refused(_)));

        let long_param = "a".repeat(65);
        let long_param_src = format!(
            r#"shape Out
  ok: boolean

export operation bad_param({long_param}: string): Out
  Out(ok=true)

event client started()
component App
  on started
    done
  action done
    exit
"#
        );
        assert!(matches!(compile_main(&long_param_src), Compiled::Refused(_)));

        // 10. Repeated large enum literals (even through an unused helper arg) must hit the IR byte cap.
        let big_enum = "e".repeat(4_096);
        let repeat_80_enum = (0..80).map(|_| "big_enum_val()").collect::<Vec<_>>().join(", ");
        let dup_enum_src = format!(
            r#"shape Out
  ok: boolean

fn big_enum_val(): enum<"{big_enum}"> = "{big_enum}"
fn drop_list(xs: enum<"{big_enum}">[]): boolean = true

export operation bloat_enum(): Out
  Out(ok=drop_list(xs=[{repeat_80_enum}]))

event client started()
component App
  on started
    done
  action done
    exit
"#
        );
        assert!(
            matches!(compile_main(&dup_enum_src), Compiled::Refused(_)),
            "repeated 4 KiB enum literal must hit IR byte cap"
        );

        // 11. A 65-character local `let` binding lowers to a bounded <= 64-byte identifier.
        let long_local = "v".repeat(65);
        let long_local_src = format!(
            r#"shape Out
  n: number

export operation ok_long_local(x: number): Out
  let {long_local} = x + 1
  Out(n={long_local})

event client started()
component App
  on started
    done
  action done
    exit
"#
        );
        match compile_main(&long_local_src) {
            Compiled::Built(built) => {
                let prog = &built.exported_operations.programs[0];
                let primer_plan::OperationStep::Let { bind, .. } = &prog.steps[0] else {
                    panic!("expected Let step");
                };
                assert!(bind.len() <= primer_plan::MAX_OPERATION_NAME_BYTES, "bind too long: {bind}");
                match OperationMachine::start(
                    prog,
                    op_obj(vec![("x", OpValue::Number(41.0))]),
                    BTreeMap::new(),
                    OperationLimits::default(),
                ) {
                    OperationOutcome::Returned { canonical_json, .. } => {
                        assert_eq!(canonical_json, "{\"n\":42}");
                    }
                    other => panic!("expected Returned, got {other:?}"),
                }
            }
            Compiled::Refused(r) => {
                panic!("65-char local let should lower to bounded var, got:\n{}", r.text(&[("main.pr", &long_local_src)]));
            }
        }
    }

    #[test]
    fn collect_shader_specs_discovers_shaders_in_named_slots_and_fallbacks() {
        let shader = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(1.0, 0.0, 0.0, 1.0);
}
"#;
        let main = r#"use shader from "nux/graphics"

routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Card
  slot lead
  slot fallback_only
  view
    column
      children lead
      children fallback_only
        shader "shaders/fb.wgsl" width=40 height=40 geometry="grid(4, 4)"

component Home
  view
    Card
      slot lead
        shader "shaders/lead.wgsl" width=40 height=40 geometry="grid(8, 8)"
"#;
        let files = [
            ("main.pr", main),
            ("shaders/lead.wgsl", shader),
            ("shaders/fb.wgsl", shader),
        ];
        let checked = primer_compile::check(&files, "main")
            .unwrap_or_else(|e| panic!("shader slots check failed:\n{}", e.text(&files)));
        let specs = collect_shader_specs(&checked);
        assert_eq!(
            specs.get("shaders/lead.wgsl"),
            Some(&ShaderCompileSpec::Hook {
                hook_kind: scripted_resource_compiler::ShaderHookKind::Surface,
                geometry: scripted_resource_compiler::ShaderGeometryKind::Grid,
            })
        );
        assert_eq!(
            specs.get("shaders/fb.wgsl"),
            Some(&ShaderCompileSpec::Hook {
                hook_kind: scripted_resource_compiler::ShaderHookKind::Surface,
                geometry: scripted_resource_compiler::ShaderGeometryKind::Grid,
            })
        );
    }
}
