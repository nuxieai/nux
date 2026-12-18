//! Canonical RSTB v4 / `ShaderAsset` container encoding.
//!
//! The wire layout follows `ShaderAsset::decode` in the pinned Rive runtime:
//!
//! ```text
//! magic   u32 = 0x52535442 ("RSTB")
//! version u16 = 4
//! variant_count u8
//! section_count u8
//! variant_count × { target u8, blob_offset u32, blob_size u32 }
//! section_count × { tag u8, length u16, payload[length] }
//! ... blob data ...
//! ```
//!
//! `blob_offset` is relative to the blob-data region after the section table.
//! The WebGPU source variant uses Rive's whole-module entry container from
//! `ore_rstb_entry_container.hpp`:
//!
//! ```text
//! count u8
//! count × { stage u8, logical string, physical string }
//! source_length u32
//! source[source_length]
//! ```
//!
//! Strings are a little-endian `u16` byte length followed by UTF-8 bytes.

use nux_ore_metal::rstb_entry_bindings::kRstbEntryBindingsTag;
use sha2::{Digest, Sha256};

use crate::shader::ShaderAssemblyError;
use crate::shader::assemble::{TARGET_WGSL_BINDING_MAP, TARGET_WGSL_SOURCE};
use crate::shader::glsl::{
    SECTION_TEXTURE_SAMPLER_PAIRS, TARGET_GLSL_BINDING_MAP, TARGET_GLSL_FRAGMENT_FIXUP,
    TARGET_GLSL_SOURCE, TARGET_GLSL_VERTEX_FIXUP,
};
use crate::shader::metal::{
    SECTION_SUPPLEMENTAL_REFLECTION, TARGET_METAL_BINDING_MAP, TARGET_METAL_SOURCE,
};
use crate::shader::nxif::{SECTION_NUX_INTERFACE, decode_shader_interface};
use crate::shader::vulkan::{TARGET_VULKAN_SPIRV_BINDING_MAP, TARGET_VULKAN_SPIRV_SOURCE};

pub(crate) const RSTB_MAGIC: u32 = 0x5253_5442;
pub(crate) const RSTB_VERSION: u16 = 4;
pub(crate) const MAX_RSTB_BYTES: usize = 4 * 1024 * 1024;
pub(crate) const MAX_SHADER_MODULE_BYTES: usize = 1024 * 1024;
const SECTION_ENTRY_BINDINGS: u8 = kRstbEntryBindingsTag;
const BINDING_MAP_BLOB_VERSION: u8 = 3;
const BINDING_MAP_ALLOCATOR_VERSION: u8 = 2;
const BINDING_MAP_LEGACY_ENTRY_WIRE_SIZE: usize = 14;
const SUPPLEMENTAL_REFLECTION_VERSION: u8 = 1;

/// Target platform profile selecting which RSTB v4 shader backend variants and
/// metadata sections are retained in a compiled shader artifact.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RstbTargetProfile {
    /// Retain all GPU backend variants (WebGPU, WebGL2, Apple Metal, Vulkan
    /// SPIR-V) and metadata sections.
    #[default]
    All,
    /// Retain Apple Metal MSL (`target = 2`), its binding map (`target = 10`),
    /// digest-bound supplemental reflection (`section = 128`), and shared
    /// metadata sections (`1`, `2`, `129`).
    AppleMetal,
    /// Retain Vulkan SPIR-V (`target = 5`), its binding map (`target = 13`),
    /// and shared metadata sections (`1`, `2`, `129`).
    AndroidVulkan,
    /// Retain browser WebGPU (`targets = 0, 16`) and WebGL2 (`targets = 1, 11,
    /// 14, 15`) variants and shared metadata sections (`1`, `2`, `129`).
    Web,
}

impl RstbTargetProfile {
    /// Canonical CLI/wire identifier for this target profile.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::AppleMetal => "apple",
            Self::AndroidVulkan => "android",
            Self::Web => "web",
        }
    }

    /// Parses a canonical profile name (`"all"`, `"apple"`, `"android"`, `"web"`).
    pub fn parse_name(name: &str) -> Option<Self> {
        match name {
            "all" => Some(Self::All),
            "apple" => Some(Self::AppleMetal),
            "android" => Some(Self::AndroidVulkan),
            "web" => Some(Self::Web),
            _ => None,
        }
    }

    /// Backend shader target names reported in `nux.bundle.v2`'s
    /// `compiler.shaderTargets` field.
    pub const fn manifest_shader_targets(self) -> &'static [&'static str] {
        match self {
            Self::All => &["wgsl", "glsl", "metal", "spirv"],
            Self::AppleMetal => &["metal"],
            Self::AndroidVulkan => &["spirv"],
            Self::Web => &["wgsl", "glsl"],
        }
    }

    /// Whether this profile retains any native GPU shader target (Apple Metal
    /// MSL or Vulkan SPIR-V).
    pub const fn includes_native_targets(self) -> bool {
        matches!(self, Self::All | Self::AppleMetal | Self::AndroidVulkan)
    }

    /// Whether RSTB v4 variant `target` is retained by this profile.
    pub const fn retains_variant(self, target: u8) -> bool {
        match self {
            Self::All => true,
            Self::AppleMetal => {
                matches!(target, TARGET_METAL_SOURCE | TARGET_METAL_BINDING_MAP)
            }
            Self::AndroidVulkan => matches!(
                target,
                TARGET_VULKAN_SPIRV_SOURCE | TARGET_VULKAN_SPIRV_BINDING_MAP
            ),
            Self::Web => matches!(
                target,
                TARGET_WGSL_SOURCE
                    | TARGET_WGSL_BINDING_MAP
                    | TARGET_GLSL_SOURCE
                    | TARGET_GLSL_BINDING_MAP
                    | TARGET_GLSL_VERTEX_FIXUP
                    | TARGET_GLSL_FRAGMENT_FIXUP
            ),
        }
    }

    /// Variant targets that must be present and non-empty when slicing for this profile.
    pub const fn required_variants(self) -> &'static [u8] {
        match self {
            Self::All => &[],
            Self::AppleMetal => &[TARGET_METAL_SOURCE, TARGET_METAL_BINDING_MAP],
            Self::AndroidVulkan => &[TARGET_VULKAN_SPIRV_SOURCE, TARGET_VULKAN_SPIRV_BINDING_MAP],
            Self::Web => &[
                TARGET_WGSL_SOURCE,
                TARGET_WGSL_BINDING_MAP,
                TARGET_GLSL_SOURCE,
                TARGET_GLSL_BINDING_MAP,
                TARGET_GLSL_VERTEX_FIXUP,
                TARGET_GLSL_FRAGMENT_FIXUP,
            ],
        }
    }

    /// Whether RSTB v4 metadata section `tag` is retained by this profile.
    pub const fn retains_section(self, tag: u8) -> bool {
        match self {
            Self::All => true,
            Self::AppleMetal => matches!(
                tag,
                SECTION_TEXTURE_SAMPLER_PAIRS
                    | SECTION_ENTRY_BINDINGS
                    | SECTION_SUPPLEMENTAL_REFLECTION
                    | SECTION_NUX_INTERFACE
            ),
            Self::AndroidVulkan | Self::Web => matches!(
                tag,
                SECTION_TEXTURE_SAMPLER_PAIRS | SECTION_ENTRY_BINDINGS | SECTION_NUX_INTERFACE
            ),
        }
    }

    /// Metadata section tags that must be present and non-empty when slicing for this profile.
    pub const fn required_sections(self) -> &'static [u8] {
        match self {
            Self::AppleMetal => &[SECTION_SUPPLEMENTAL_REFLECTION],
            Self::All | Self::AndroidVulkan | Self::Web => &[],
        }
    }
}

impl std::fmt::Display for RstbTargetProfile {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl std::str::FromStr for RstbTargetProfile {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse_name(s).ok_or_else(|| {
            format!("unknown RSTB target profile `{s}` (expected `all`, `apple`, `android`, or `web`)")
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RstbVariant {
    pub target: u8,
    pub blob: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RstbSection {
    pub tag: u8,
    pub payload: Vec<u8>,
}

fn put_u16(bytes: &mut Vec<u8>, value: u16) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn put_u32(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

/// Encode one complete RSTB v4 container.
pub(crate) fn encode_rstb_container(variants: &[RstbVariant], sections: &[RstbSection]) -> Vec<u8> {
    assert!(
        variants.len() <= u8::MAX as usize,
        "RSTB variant count is u8"
    );
    assert!(
        sections.len() <= u8::MAX as usize,
        "RSTB section count is u8"
    );
    assert!(
        variants
            .iter()
            .all(|variant| variant.blob.len() <= u32::MAX as usize),
        "RSTB variant size is u32"
    );
    assert!(
        sections
            .iter()
            .all(|section| section.payload.len() <= u16::MAX as usize),
        "RSTB section size is u16"
    );

    let mut bytes = Vec::new();
    put_u32(&mut bytes, RSTB_MAGIC);
    put_u16(&mut bytes, RSTB_VERSION);
    bytes.push(variants.len() as u8);
    bytes.push(sections.len() as u8);

    let mut running_offset = 0u32;
    for variant in variants {
        bytes.push(variant.target);
        put_u32(&mut bytes, running_offset);
        put_u32(&mut bytes, variant.blob.len() as u32);
        running_offset = running_offset
            .checked_add(variant.blob.len() as u32)
            .expect("RSTB blob-data size is u32");
    }

    for section in sections {
        bytes.push(section.tag);
        put_u16(&mut bytes, section.payload.len() as u16);
        bytes.extend_from_slice(&section.payload);
    }

    for variant in variants {
        bytes.extend_from_slice(&variant.blob);
    }
    bytes
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WholeModuleEntry {
    pub stage: u8,
    pub logical: String,
    pub physical: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WholeModuleSource {
    pub entries: Vec<WholeModuleEntry>,
    pub source: Vec<u8>,
}

/// One entry in an RSTB per-entry source container (GLSL/HLSL targets).
///
/// Unlike whole-module targets, each record owns the source compiled for its
/// exact stage and logical entry point. GLSL's physical entry point is always
/// `main`, while `logical` keeps the authored WGSL name used by script lookup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PerEntrySource {
    pub stage: u8,
    pub logical: String,
    pub physical: String,
    pub source: Vec<u8>,
}

fn put_string(bytes: &mut Vec<u8>, value: &str) {
    put_u16(bytes, value.len() as u16);
    bytes.extend_from_slice(value.as_bytes());
}

/// Build Rive's whole-module source container. Returns `None` when a valid
/// WGSL module cannot fit the frozen integer widths of the RSTB v4 format.
pub(crate) fn encode_whole_module_source_container(
    entries: &[WholeModuleEntry],
    source: &[u8],
) -> Option<Vec<u8>> {
    if entries.len() > u8::MAX as usize
        || source.len() > u32::MAX as usize
        || entries.iter().any(|entry| {
            entry.stage > 2
                || entry.logical.len() > u16::MAX as usize
                || entry.physical.len() > u16::MAX as usize
        })
    {
        return None;
    }

    let mut bytes = Vec::new();
    bytes.push(entries.len() as u8);
    for entry in entries {
        bytes.push(entry.stage);
        put_string(&mut bytes, &entry.logical);
        put_string(&mut bytes, &entry.physical);
    }
    put_u32(&mut bytes, source.len() as u32);
    bytes.extend_from_slice(source);
    Some(bytes)
}

/// Build Rive's per-entry source container used by GLSL and HLSL targets.
pub(crate) fn encode_per_entry_source_container(entries: &[PerEntrySource]) -> Option<Vec<u8>> {
    if entries.len() > u8::MAX as usize
        || entries.iter().any(|entry| {
            entry.stage > 2
                || entry.logical.len() > u16::MAX as usize
                || entry.physical.len() > u16::MAX as usize
                || entry.source.len() > u32::MAX as usize
        })
    {
        return None;
    }

    let mut bytes = Vec::new();
    bytes.push(entries.len() as u8);
    for entry in entries {
        bytes.push(entry.stage);
        put_string(&mut bytes, &entry.logical);
        put_string(&mut bytes, &entry.physical);
        put_u32(&mut bytes, entry.source.len() as u32);
        bytes.extend_from_slice(&entry.source);
    }
    Some(bytes)
}

fn read_u16(bytes: &[u8], cursor: &mut usize) -> Option<u16> {
    let end = cursor.checked_add(2).filter(|end| *end <= bytes.len())?;
    let value = u16::from_le_bytes(bytes[*cursor..end].try_into().ok()?);
    *cursor = end;
    Some(value)
}

fn read_u32(bytes: &[u8], cursor: &mut usize) -> Option<u32> {
    let end = cursor.checked_add(4).filter(|end| *end <= bytes.len())?;
    let value = u32::from_le_bytes(bytes[*cursor..end].try_into().ok()?);
    *cursor = end;
    Some(value)
}

fn read_string(bytes: &[u8], cursor: &mut usize) -> Option<String> {
    let length = read_u16(bytes, cursor)? as usize;
    let end = cursor
        .checked_add(length)
        .filter(|end| *end <= bytes.len())?;
    let value = std::str::from_utf8(&bytes[*cursor..end]).ok()?.to_owned();
    *cursor = end;
    Some(value)
}

/// Decode a canonical whole-module source container.
///
/// Unlike the runtime's bounded reader, this compiler-side validator also
/// rejects trailing bytes so a successfully decoded value has one encoding.
pub(crate) fn decode_whole_module_source_container(bytes: &[u8]) -> Option<WholeModuleSource> {
    let (&entry_count, _) = bytes.split_first()?;
    let mut cursor = 1usize;
    let mut entries = Vec::with_capacity(entry_count as usize);
    for _ in 0..entry_count {
        let stage = *bytes.get(cursor)?;
        cursor += 1;
        if stage > 2 {
            return None;
        }
        entries.push(WholeModuleEntry {
            stage,
            logical: read_string(bytes, &mut cursor)?,
            physical: read_string(bytes, &mut cursor)?,
        });
    }

    let source_length = read_u32(bytes, &mut cursor)? as usize;
    let source_end = cursor
        .checked_add(source_length)
        .filter(|end| *end == bytes.len())?;
    Some(WholeModuleSource {
        entries,
        source: bytes[cursor..source_end].to_vec(),
    })
}

/// Decode one canonical per-entry source container.
pub(crate) fn decode_per_entry_source_container(bytes: &[u8]) -> Option<Vec<PerEntrySource>> {
    let (&entry_count, _) = bytes.split_first()?;
    let mut cursor = 1usize;
    let mut entries = Vec::with_capacity(entry_count as usize);
    for _ in 0..entry_count {
        let stage = *bytes.get(cursor)?;
        cursor += 1;
        if stage > 2 {
            return None;
        }
        let logical = read_string(bytes, &mut cursor)?;
        let physical = read_string(bytes, &mut cursor)?;
        let source_length = read_u32(bytes, &mut cursor)? as usize;
        let source_end = cursor
            .checked_add(source_length)
            .filter(|end| *end <= bytes.len())?;
        entries.push(PerEntrySource {
            stage,
            logical,
            physical,
            source: bytes[cursor..source_end].to_vec(),
        });
        cursor = source_end;
    }
    (cursor == bytes.len()).then_some(entries)
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct DecodedRstb {
    pub version: u16,
    pub variants: Vec<RstbVariant>,
    pub sections: Vec<RstbSection>,
}

/// Parse one complete canonical RSTB v4 container.
///
/// Variant blobs must be tightly packed in descriptor order. The Rive runtime
/// accepts non-canonical aliases and unused trailing bytes, but compiler output
/// deliberately has one deterministic encoding.
pub(crate) fn decode_rstb_container(bytes: &[u8]) -> Option<DecodedRstb> {
    if bytes.len() < 8 {
        return None;
    }
    let mut cursor = 0usize;
    if read_u32(bytes, &mut cursor)? != RSTB_MAGIC {
        return None;
    }
    let version = read_u16(bytes, &mut cursor)?;
    if version != RSTB_VERSION {
        return None;
    }
    let variant_count = *bytes.get(cursor)? as usize;
    cursor += 1;
    let section_count = *bytes.get(cursor)? as usize;
    cursor += 1;

    let mut descriptors = Vec::with_capacity(variant_count);
    for _ in 0..variant_count {
        let target = *bytes.get(cursor)?;
        cursor += 1;
        let offset = read_u32(bytes, &mut cursor)? as usize;
        let size = read_u32(bytes, &mut cursor)? as usize;
        descriptors.push((target, offset, size));
    }

    let mut sections = Vec::with_capacity(section_count);
    for _ in 0..section_count {
        let tag = *bytes.get(cursor)?;
        cursor += 1;
        let length = read_u16(bytes, &mut cursor)? as usize;
        let end = cursor
            .checked_add(length)
            .filter(|end| *end <= bytes.len())?;
        sections.push(RstbSection {
            tag,
            payload: bytes[cursor..end].to_vec(),
        });
        cursor = end;
    }

    let blob_data_start = cursor;
    let blob_data_length = bytes.len().checked_sub(blob_data_start)?;
    let mut canonical_offset = 0usize;
    let mut variants = Vec::with_capacity(variant_count);
    for (target, offset, size) in descriptors {
        if offset != canonical_offset {
            return None;
        }
        canonical_offset = canonical_offset.checked_add(size)?;
        if canonical_offset > blob_data_length {
            return None;
        }
        let start = blob_data_start.checked_add(offset)?;
        let end = start.checked_add(size)?;
        variants.push(RstbVariant {
            target,
            blob: bytes[start..end].to_vec(),
        });
    }
    if canonical_offset != blob_data_length {
        return None;
    }

    Some(DecodedRstb {
        version,
        variants,
        sections,
    })
}

/// Slices a bare canonical RSTB v4 container to the variants and metadata
/// sections required by `profile`.
///
/// Fails closed on oversized, truncated, malformed, non-canonically packed,
/// duplicate-target, or incomplete inputs (including when any variant or
/// section required by `profile` is missing or empty).
pub(crate) fn slice_rstb_container(
    rstb_bytes: &[u8],
    profile: RstbTargetProfile,
) -> Result<Vec<u8>, ShaderAssemblyError> {
    if rstb_bytes.len() > MAX_RSTB_BYTES {
        return Err(ShaderAssemblyError(format!(
            "ShaderAsset RSTB exceeds {MAX_RSTB_BYTES} bytes"
        )));
    }
    let malformed = || ShaderAssemblyError("ShaderAsset RSTB table is malformed".into());
    let mut cursor = 0usize;
    if read_u32(rstb_bytes, &mut cursor).ok_or_else(malformed)? != RSTB_MAGIC
        || read_u16(rstb_bytes, &mut cursor).ok_or_else(malformed)? != RSTB_VERSION
    {
        return Err(malformed());
    }
    let variant_count = usize::from(*rstb_bytes.get(cursor).ok_or_else(malformed)?);
    cursor = cursor.checked_add(1).ok_or_else(malformed)?;
    let section_count = usize::from(*rstb_bytes.get(cursor).ok_or_else(malformed)?);
    cursor = cursor.checked_add(1).ok_or_else(malformed)?;

    let mut descriptors = Vec::with_capacity(variant_count);
    let mut seen_targets = [false; 256];
    for _ in 0..variant_count {
        let target = *rstb_bytes.get(cursor).ok_or_else(malformed)?;
        cursor = cursor.checked_add(1).ok_or_else(malformed)?;
        if let Some(seen) = seen_targets.get_mut(usize::from(target)) {
            if *seen {
                return Err(ShaderAssemblyError(format!(
                    "ShaderAsset RSTB contains duplicate variant target {target}"
                )));
            }
            *seen = true;
        }
        let offset = read_u32(rstb_bytes, &mut cursor).ok_or_else(malformed)?;
        let size = read_u32(rstb_bytes, &mut cursor).ok_or_else(malformed)?;
        descriptors.push((target, offset, size));
    }

    let mut parsed_sections = Vec::with_capacity(section_count);
    let mut seen_supplemental = false;
    let mut seen_nxif = false;
    for _ in 0..section_count {
        let tag = *rstb_bytes.get(cursor).ok_or_else(malformed)?;
        cursor = cursor.checked_add(1).ok_or_else(malformed)?;
        let length = usize::from(read_u16(rstb_bytes, &mut cursor).ok_or_else(malformed)?);
        let end = cursor.checked_add(length).ok_or_else(malformed)?;
        let payload = rstb_bytes.get(cursor..end).ok_or_else(malformed)?;
        cursor = end;
        if tag == SECTION_SUPPLEMENTAL_REFLECTION {
            if seen_supplemental {
                return Err(ShaderAssemblyError(
                    "duplicate supplemental reflection sections".into(),
                ));
            }
            seen_supplemental = true;
        } else if tag == SECTION_NUX_INTERFACE {
            if seen_nxif {
                return Err(ShaderAssemblyError("duplicate NXIF sections".into()));
            }
            seen_nxif = true;
        }
        parsed_sections.push((tag, payload));
    }

    let blob_data = rstb_bytes.get(cursor..).ok_or_else(malformed)?;
    let mut expected_offset = 0usize;
    let mut kept_variants: Vec<(u8, &[u8])> = Vec::with_capacity(variant_count);
    for (target, offset, size) in descriptors {
        let offset = usize::try_from(offset).map_err(|_| malformed())?;
        let size = usize::try_from(size).map_err(|_| malformed())?;
        if offset != expected_offset {
            return Err(ShaderAssemblyError(
                "ShaderAsset RSTB variant blobs are not canonically packed".into(),
            ));
        }
        let end = expected_offset.checked_add(size).ok_or_else(malformed)?;
        let blob = blob_data.get(offset..end).ok_or_else(malformed)?;
        expected_offset = end;
        if profile.retains_variant(target) {
            kept_variants.push((target, blob));
        }
    }
    if expected_offset != blob_data.len() {
        return Err(ShaderAssemblyError(
            "ShaderAsset RSTB has trailing bytes after variant blobs".into(),
        ));
    }

    let kept_sections: Vec<(u8, &[u8])> = parsed_sections
        .into_iter()
        .filter(|(tag, _)| profile.retains_section(*tag))
        .collect();

    let has_raw_variant = |target: u8| kept_variants.iter().any(|(t, _)| *t == target);
    let has_raw_section = |tag: u8| kept_sections.iter().any(|(t, _)| *t == tag);
    let has_variant = |target: u8| {
        kept_variants
            .iter()
            .any(|(t, blob)| *t == target && !blob.is_empty())
    };
    let has_section = |tag: u8| {
        kept_sections
            .iter()
            .any(|(t, payload)| *t == tag && !payload.is_empty())
    };

    let has_any_webgpu =
        has_raw_variant(TARGET_WGSL_SOURCE) || has_raw_variant(TARGET_WGSL_BINDING_MAP);
    let webgpu_complete = has_variant(TARGET_WGSL_SOURCE) && has_variant(TARGET_WGSL_BINDING_MAP);
    if has_any_webgpu && !webgpu_complete {
        return Err(ShaderAssemblyError(
            "ShaderAsset RSTB contains an incomplete WebGPU backend target set".into(),
        ));
    }

    let has_any_webgl2 = has_raw_variant(TARGET_GLSL_SOURCE)
        || has_raw_variant(TARGET_GLSL_BINDING_MAP)
        || has_raw_variant(TARGET_GLSL_VERTEX_FIXUP)
        || has_raw_variant(TARGET_GLSL_FRAGMENT_FIXUP);
    let webgl2_complete = has_variant(TARGET_GLSL_SOURCE)
        && has_variant(TARGET_GLSL_BINDING_MAP)
        && has_variant(TARGET_GLSL_VERTEX_FIXUP)
        && has_variant(TARGET_GLSL_FRAGMENT_FIXUP);
    if has_any_webgl2 && !webgl2_complete {
        return Err(ShaderAssemblyError(
            "ShaderAsset RSTB contains an incomplete WebGL2 backend target set".into(),
        ));
    }

    let has_any_metal = has_raw_variant(TARGET_METAL_SOURCE)
        || has_raw_variant(TARGET_METAL_BINDING_MAP)
        || has_raw_section(SECTION_SUPPLEMENTAL_REFLECTION);
    let metal_complete = has_variant(TARGET_METAL_SOURCE)
        && has_variant(TARGET_METAL_BINDING_MAP)
        && has_section(SECTION_SUPPLEMENTAL_REFLECTION);
    if has_any_metal && !metal_complete {
        return Err(ShaderAssemblyError(
            "ShaderAsset RSTB contains an incomplete Apple Metal backend target set".into(),
        ));
    }

    let has_any_vulkan = has_raw_variant(TARGET_VULKAN_SPIRV_SOURCE)
        || has_raw_variant(TARGET_VULKAN_SPIRV_BINDING_MAP);
    let vulkan_complete =
        has_variant(TARGET_VULKAN_SPIRV_SOURCE) && has_variant(TARGET_VULKAN_SPIRV_BINDING_MAP);
    if has_any_vulkan && !vulkan_complete {
        return Err(ShaderAssemblyError(
            "ShaderAsset RSTB contains an incomplete Vulkan SPIR-V backend target set".into(),
        ));
    }

    if !(webgpu_complete || webgl2_complete || metal_complete || vulkan_complete) {
        return Err(ShaderAssemblyError(
            "ShaderAsset RSTB contains no complete usable backend target".into(),
        ));
    }

    for &required in profile.required_variants() {
        if !has_variant(required) {
            return Err(ShaderAssemblyError(format!(
                "ShaderAsset RSTB is missing required {profile} variant target {required}"
            )));
        }
    }
    for &required in profile.required_sections() {
        if !has_section(required) {
            return Err(ShaderAssemblyError(format!(
                "ShaderAsset RSTB is missing required {profile} section tag {required}"
            )));
        }
    }

    validate_retained_payloads(
        &kept_variants,
        &kept_sections,
        webgpu_complete,
        webgl2_complete,
        metal_complete,
        vulkan_complete,
    )?;

    encode_sliced_rstb(&kept_variants, &kept_sections)
}

fn read_u8_checked(bytes: &[u8], cursor: &mut usize, label: &str) -> Result<u8, ShaderAssemblyError> {
    let value = *bytes
        .get(*cursor)
        .ok_or_else(|| ShaderAssemblyError(format!("ShaderAsset RSTB {label} is truncated")))?;
    *cursor = cursor
        .checked_add(1)
        .ok_or_else(|| ShaderAssemblyError(format!("ShaderAsset RSTB {label} overflow")))?;
    Ok(value)
}

fn read_u16_checked(
    bytes: &[u8],
    cursor: &mut usize,
    label: &str,
) -> Result<u16, ShaderAssemblyError> {
    read_u16(bytes, cursor)
        .ok_or_else(|| ShaderAssemblyError(format!("ShaderAsset RSTB {label} is truncated")))
}

fn read_u32_checked(
    bytes: &[u8],
    cursor: &mut usize,
    label: &str,
) -> Result<u32, ShaderAssemblyError> {
    read_u32(bytes, cursor)
        .ok_or_else(|| ShaderAssemblyError(format!("ShaderAsset RSTB {label} is truncated")))
}

fn read_u64_checked(
    bytes: &[u8],
    cursor: &mut usize,
    label: &str,
) -> Result<u64, ShaderAssemblyError> {
    let slice = read_bytes_checked(bytes, cursor, 8, label)?;
    let arr: [u8; 8] = slice
        .try_into()
        .map_err(|_| ShaderAssemblyError(format!("ShaderAsset RSTB {label} is truncated")))?;
    Ok(u64::from_le_bytes(arr))
}

fn read_bytes_checked<'a>(
    bytes: &'a [u8],
    cursor: &mut usize,
    len: usize,
    label: &str,
) -> Result<&'a [u8], ShaderAssemblyError> {
    let end = cursor
        .checked_add(len)
        .filter(|&end| end <= bytes.len())
        .ok_or_else(|| ShaderAssemblyError(format!("ShaderAsset RSTB {label} is truncated")))?;
    let slice = bytes
        .get(*cursor..end)
        .ok_or_else(|| ShaderAssemblyError(format!("ShaderAsset RSTB {label} is truncated")))?;
    *cursor = end;
    Ok(slice)
}

fn read_utf8_string_checked(
    bytes: &[u8],
    cursor: &mut usize,
    label: &str,
) -> Result<String, ShaderAssemblyError> {
    let len = usize::from(read_u16_checked(bytes, cursor, label)?);
    let raw = read_bytes_checked(bytes, cursor, len, label)?;
    std::str::from_utf8(raw)
        .map(str::to_owned)
        .map_err(|_| ShaderAssemblyError(format!("ShaderAsset RSTB {label} is not UTF-8")))
}

fn validate_retained_payloads(
    kept_variants: &[(u8, &[u8])],
    kept_sections: &[(u8, &[u8])],
    webgpu_complete: bool,
    webgl2_complete: bool,
    metal_complete: bool,
    vulkan_complete: bool,
) -> Result<(), ShaderAssemblyError> {
    let variant_blob = |target: u8| -> Option<&[u8]> {
        kept_variants
            .iter()
            .find(|(t, _)| *t == target)
            .map(|(_, blob)| *blob)
    };
    let section_payload = |tag: u8| -> Option<&[u8]> {
        kept_sections
            .iter()
            .find(|(t, _)| *t == tag)
            .map(|(_, payload)| *payload)
    };

    if webgpu_complete {
        let wgsl_src = variant_blob(TARGET_WGSL_SOURCE)
            .ok_or_else(|| ShaderAssemblyError("ShaderAsset RSTB missing WebGPU WGSL source".into()))?;
        let wgsl_map = variant_blob(TARGET_WGSL_BINDING_MAP).ok_or_else(|| {
            ShaderAssemblyError("ShaderAsset RSTB missing WebGPU binding map".into())
        })?;
        let _ = validate_whole_module_container(TARGET_WGSL_SOURCE, wgsl_src, true)?;
        let _ = validate_binding_map_payload(TARGET_WGSL_BINDING_MAP, wgsl_map)?;
    }

    if webgl2_complete {
        let glsl_src = variant_blob(TARGET_GLSL_SOURCE).ok_or_else(|| {
            ShaderAssemblyError("ShaderAsset RSTB missing WebGL2 GLSL source".into())
        })?;
        let glsl_map = variant_blob(TARGET_GLSL_BINDING_MAP).ok_or_else(|| {
            ShaderAssemblyError("ShaderAsset RSTB missing WebGL2 binding map".into())
        })?;
        let glsl_vs_fixup = variant_blob(TARGET_GLSL_VERTEX_FIXUP).ok_or_else(|| {
            ShaderAssemblyError("ShaderAsset RSTB missing WebGL2 vertex fixup".into())
        })?;
        let glsl_fs_fixup = variant_blob(TARGET_GLSL_FRAGMENT_FIXUP).ok_or_else(|| {
            ShaderAssemblyError("ShaderAsset RSTB missing WebGL2 fragment fixup".into())
        })?;
        validate_per_entry_glsl(glsl_src)?;
        let _ = validate_binding_map_payload(TARGET_GLSL_BINDING_MAP, glsl_map)?;
        validate_gl_fixup("vertex", glsl_vs_fixup)?;
        validate_gl_fixup("fragment", glsl_fs_fixup)?;
    }

    if metal_complete {
        let metal_src = variant_blob(TARGET_METAL_SOURCE).ok_or_else(|| {
            ShaderAssemblyError("ShaderAsset RSTB missing Apple Metal MSL source".into())
        })?;
        let metal_map = variant_blob(TARGET_METAL_BINDING_MAP).ok_or_else(|| {
            ShaderAssemblyError("ShaderAsset RSTB missing Apple Metal binding map".into())
        })?;
        let reflection = section_payload(SECTION_SUPPLEMENTAL_REFLECTION).ok_or_else(|| {
            ShaderAssemblyError(
                "ShaderAsset RSTB missing Apple Metal supplemental reflection".into(),
            )
        })?;
        let entries = validate_whole_module_container(TARGET_METAL_SOURCE, metal_src, true)?;
        let bindings = validate_binding_map_payload(TARGET_METAL_BINDING_MAP, metal_map)?;
        validate_supplemental_reflection(reflection, metal_src, metal_map, &entries, &bindings)?;
    }

    if vulkan_complete {
        let spirv_src = variant_blob(TARGET_VULKAN_SPIRV_SOURCE).ok_or_else(|| {
            ShaderAssemblyError("ShaderAsset RSTB missing Vulkan SPIR-V source".into())
        })?;
        let spirv_map = variant_blob(TARGET_VULKAN_SPIRV_BINDING_MAP).ok_or_else(|| {
            ShaderAssemblyError("ShaderAsset RSTB missing Vulkan SPIR-V binding map".into())
        })?;
        let _ = validate_whole_module_container(TARGET_VULKAN_SPIRV_SOURCE, spirv_src, false)?;
        let _ = validate_binding_map_payload(TARGET_VULKAN_SPIRV_BINDING_MAP, spirv_map)?;
    }

    for &(tag, payload) in kept_sections {
        match tag {
            SECTION_NUX_INTERFACE => {
                if decode_shader_interface(payload).is_none() {
                    return Err(ShaderAssemblyError(
                        "ShaderAsset RSTB NXIF section is malformed".into(),
                    ));
                }
            }
            SECTION_TEXTURE_SAMPLER_PAIRS => {
                validate_texture_sampler_pairs_section(payload)?;
            }
            SECTION_ENTRY_BINDINGS => {
                validate_entry_bindings_section(payload)?;
            }
            SECTION_SUPPLEMENTAL_REFLECTION => {
                // Validated together with target 2 & target 10 when `metal_complete`.
            }
            _ => {}
        }
    }

    Ok(())
}

fn validate_whole_module_container(
    target: u8,
    blob: &[u8],
    require_utf8_source: bool,
) -> Result<Vec<(u8, String, String)>, ShaderAssemblyError> {
    let mut cursor = 0usize;
    let entry_count = usize::from(read_u8_checked(blob, &mut cursor, "entry count")?);
    if entry_count == 0 {
        return Err(ShaderAssemblyError(
            "ShaderAsset whole-module entry table is empty".into(),
        ));
    }
    let mut entries = Vec::with_capacity(entry_count);
    for _ in 0..entry_count {
        let stage = read_u8_checked(blob, &mut cursor, "stage")?;
        if stage > 2 {
            return Err(ShaderAssemblyError(format!(
                "ShaderAsset whole-module stage {stage} is unsupported"
            )));
        }
        let logical = read_utf8_string_checked(blob, &mut cursor, "logical entry point")?;
        let physical = read_utf8_string_checked(blob, &mut cursor, "physical entry point")?;
        if logical.is_empty() || physical.is_empty() {
            return Err(ShaderAssemblyError(format!(
                "ShaderAsset target {target} entry names must not be empty"
            )));
        }
        entries.push((stage, logical, physical));
    }
    let source_length = usize::try_from(read_u32_checked(blob, &mut cursor, "source length")?)
        .map_err(|_| ShaderAssemblyError("shader source length is not addressable".into()))?;
    if source_length == 0 || source_length > MAX_SHADER_MODULE_BYTES {
        return Err(ShaderAssemblyError(format!(
            "ShaderAsset target {target} module size must be between 1 and {MAX_SHADER_MODULE_BYTES} bytes"
        )));
    }
    let source_bytes = read_bytes_checked(blob, &mut cursor, source_length, "source payload")?;
    if require_utf8_source && std::str::from_utf8(source_bytes).is_err() {
        return Err(ShaderAssemblyError(format!(
            "ShaderAsset target {target} source is not UTF-8"
        )));
    }
    if cursor != blob.len() {
        return Err(ShaderAssemblyError(format!(
            "ShaderAsset target {target} source container has trailing bytes"
        )));
    }
    Ok(entries)
}

fn validate_per_entry_glsl(blob: &[u8]) -> Result<(), ShaderAssemblyError> {
    let mut cursor = 0usize;
    let entry_count = usize::from(read_u8_checked(blob, &mut cursor, "GLSL entry count")?);
    if entry_count == 0 {
        return Err(ShaderAssemblyError(
            "ShaderAsset GLSL entry table is empty".into(),
        ));
    }
    for _ in 0..entry_count {
        let stage = read_u8_checked(blob, &mut cursor, "GLSL stage")?;
        if stage > 2 {
            return Err(ShaderAssemblyError(format!(
                "ShaderAsset WebGL2 stage {stage} is unsupported"
            )));
        }
        let logical = read_utf8_string_checked(blob, &mut cursor, "GLSL logical entry point")?;
        let physical = read_utf8_string_checked(blob, &mut cursor, "GLSL physical entry point")?;
        let source_length = usize::try_from(read_u32_checked(blob, &mut cursor, "GLSL source length")?)
            .map_err(|_| ShaderAssemblyError("GLSL source length is not addressable".into()))?;
        let source_bytes = read_bytes_checked(blob, &mut cursor, source_length, "GLSL source")?;
        if stage == 2 {
            continue;
        }
        if logical.is_empty() || physical != "main" {
            return Err(ShaderAssemblyError(
                "ShaderAsset WebGL2 entries require a logical name and physical entry 'main'"
                    .into(),
            ));
        }
        if source_length == 0 || source_length > MAX_SHADER_MODULE_BYTES {
            return Err(ShaderAssemblyError(format!(
                "ShaderAsset GLSL module size must be between 1 and {MAX_SHADER_MODULE_BYTES} bytes"
            )));
        }
        let source = std::str::from_utf8(source_bytes)
            .map_err(|_| ShaderAssemblyError("ShaderAsset GLSL source is not UTF-8".into()))?;
        if !source.starts_with("#version 300 es") {
            return Err(ShaderAssemblyError(
                "ShaderAsset WebGL2 source is not GLSL ES 3.00".into(),
            ));
        }
    }
    if cursor != blob.len() {
        return Err(ShaderAssemblyError(
            "ShaderAsset GLSL entry container has trailing bytes".into(),
        ));
    }
    Ok(())
}

fn validate_gl_fixup(stage: &str, bytes: &[u8]) -> Result<(), ShaderAssemblyError> {
    let mut cursor = 0usize;
    if read_u8_checked(bytes, &mut cursor, "GL fixup version")? != 1 {
        return Err(ShaderAssemblyError(format!(
            "ShaderAsset {stage} GL fixup has unsupported version"
        )));
    }
    let count = usize::from(read_u16_checked(bytes, &mut cursor, "GL fixup count")?);
    for _ in 0..count {
        let kind = read_u8_checked(bytes, &mut cursor, "GL fixup kind")?;
        if kind > 1 {
            return Err(ShaderAssemblyError(format!(
                "ShaderAsset {stage} GL fixup has unknown kind {kind}"
            )));
        }
        let _slot = read_u8_checked(bytes, &mut cursor, "GL fixup slot")?;
        let name = read_utf8_string_checked(bytes, &mut cursor, "GL fixup name")?;
        if name.is_empty() {
            return Err(ShaderAssemblyError(format!(
                "ShaderAsset {stage} GL fixup has an empty name"
            )));
        }
    }
    if cursor != bytes.len() {
        return Err(ShaderAssemblyError(format!(
            "ShaderAsset {stage} GL fixup has trailing bytes"
        )));
    }
    Ok(())
}

fn validate_binding_map_payload(
    target: u8,
    bytes: &[u8],
) -> Result<Vec<(u8, u8, u8)>, ShaderAssemblyError> {
    let mut cursor = 0usize;
    if read_u8_checked(bytes, &mut cursor, "binding-map blob version")? != BINDING_MAP_BLOB_VERSION {
        return Err(ShaderAssemblyError(format!(
            "ShaderAsset target {target} has unsupported binding-map blob version"
        )));
    }
    if read_u8_checked(bytes, &mut cursor, "binding-map allocator version")?
        != BINDING_MAP_ALLOCATOR_VERSION
    {
        return Err(ShaderAssemblyError(format!(
            "ShaderAsset target {target} has unsupported binding-map allocator version"
        )));
    }
    let entry_size = usize::from(read_u16_checked(bytes, &mut cursor, "binding-map entry size")?);
    if entry_size < BINDING_MAP_LEGACY_ENTRY_WIRE_SIZE {
        return Err(ShaderAssemblyError(format!(
            "ShaderAsset target {target} binding-map entries are too small"
        )));
    }
    let entry_count = usize::try_from(read_u32_checked(
        bytes,
        &mut cursor,
        "binding-map entry count",
    )?)
    .map_err(|_| ShaderAssemblyError("binding-map entry count is not addressable".into()))?;
    let group_size = usize::from(read_u16_checked(bytes, &mut cursor, "binding-map group size")?);
    let group_count = usize::from(read_u16_checked(
        bytes,
        &mut cursor,
        "binding-map group count",
    )?);
    if group_count != 0 && group_size < 9 {
        return Err(ShaderAssemblyError(
            "binding-map group rows are too small".into(),
        ));
    }
    let required_bytes = entry_count
        .checked_mul(entry_size)
        .and_then(|entries| group_count.checked_mul(group_size)?.checked_add(entries))
        .ok_or_else(|| ShaderAssemblyError("binding-map byte length overflow".into()))?;
    let remaining = bytes
        .len()
        .checked_sub(cursor)
        .ok_or_else(|| ShaderAssemblyError("binding-map length underflow".into()))?;
    if remaining != required_bytes {
        return Err(ShaderAssemblyError(format!(
            "ShaderAsset target {target} binding map has invalid byte length"
        )));
    }

    let mut bindings = Vec::with_capacity(entry_count);
    for _ in 0..entry_count {
        let row = read_bytes_checked(bytes, &mut cursor, entry_size, "binding-map entry")?;
        let group = *row
            .first()
            .ok_or_else(|| ShaderAssemblyError("binding-map entry truncated".into()))?;
        let binding = *row
            .get(1)
            .ok_or_else(|| ShaderAssemblyError("binding-map entry truncated".into()))?;
        let kind = *row
            .get(2)
            .ok_or_else(|| ShaderAssemblyError("binding-map entry truncated".into()))?;
        if kind > 6 {
            return Err(ShaderAssemblyError(format!(
                "ShaderAsset target {target} binding map has unknown resource kind {kind}"
            )));
        }
        let tex_view_dim = *row
            .get(11)
            .ok_or_else(|| ShaderAssemblyError("binding-map entry truncated".into()))?;
        if tex_view_dim > 6 {
            return Err(ShaderAssemblyError(format!(
                "ShaderAsset target {target} binding map has unknown texture view dimension {tex_view_dim}"
            )));
        }
        let tex_sample_type = *row
            .get(12)
            .ok_or_else(|| ShaderAssemblyError("binding-map entry truncated".into()))?;
        if tex_sample_type > 5 {
            return Err(ShaderAssemblyError(format!(
                "ShaderAsset target {target} binding map has unknown texture sample type {tex_sample_type}"
            )));
        }
        bindings.push((group, binding, kind));
    }
    Ok(bindings)
}

fn validate_interface_variables(
    bytes: &[u8],
    cursor: &mut usize,
    count: usize,
) -> Result<(), ShaderAssemblyError> {
    let mut seen: Vec<(u8, u16, u8, u8)> = Vec::with_capacity(count);
    for _ in 0..count {
        let binding_kind = read_u8_checked(bytes, cursor, "interface binding kind")?;
        let value = read_u16_checked(bytes, cursor, "interface binding value")?;
        let interface_type = read_u8_checked(bytes, cursor, "interface type")?;
        let interpolation = read_u8_checked(bytes, cursor, "interface interpolation")?;
        let sampling = read_u8_checked(bytes, cursor, "interface sampling")?;
        if interface_type > 12 {
            return Err(ShaderAssemblyError(
                "ShaderAsset has invalid reflected interface type".into(),
            ));
        }
        match binding_kind {
            0 => {
                if (interpolation != u8::MAX && interpolation > 2)
                    || (sampling != u8::MAX && sampling > 4)
                {
                    return Err(ShaderAssemblyError(
                        "ShaderAsset has invalid reflected interpolation or sampling".into(),
                    ));
                }
            }
            1 if interpolation == u8::MAX && sampling == u8::MAX && value <= 6 => {}
            _ => {
                return Err(ShaderAssemblyError(
                    "ShaderAsset has invalid reflected interface binding".into(),
                ));
            }
        }
        let key = (binding_kind, value, interpolation, sampling);
        if seen.contains(&key) {
            return Err(ShaderAssemblyError(
                "ShaderAsset has duplicate reflected interface binding".into(),
            ));
        }
        seen.push(key);
    }
    Ok(())
}

fn validate_supplemental_reflection(
    bytes: &[u8],
    source_container: &[u8],
    binding_map: &[u8],
    entries: &[(u8, String, String)],
    bindings: &[(u8, u8, u8)],
) -> Result<(), ShaderAssemblyError> {
    let mut cursor = 0usize;
    if read_u8_checked(bytes, &mut cursor, "reflection version")? != SUPPLEMENTAL_REFLECTION_VERSION
    {
        return Err(ShaderAssemblyError(
            "ShaderAsset has unsupported supplemental reflection version".into(),
        ));
    }
    let expected_source = read_bytes_checked(bytes, &mut cursor, 32, "reflection source digest")?;
    let expected_map =
        read_bytes_checked(bytes, &mut cursor, 32, "reflection binding-map digest")?;
    let actual_source: [u8; 32] = Sha256::digest(source_container).into();
    let actual_map: [u8; 32] = Sha256::digest(binding_map).into();
    if expected_source != actual_source || expected_map != actual_map {
        return Err(ShaderAssemblyError(
            "ShaderAsset supplemental reflection does not match target 2/10 bytes".into(),
        ));
    }

    let entry_count = usize::from(read_u8_checked(bytes, &mut cursor, "reflection entry count")?);
    if entry_count != entries.len() {
        return Err(ShaderAssemblyError(
            "ShaderAsset supplemental reflection entry count does not match MSL".into(),
        ));
    }
    for (exp_stage, exp_logical, exp_physical) in entries {
        let stage = read_u8_checked(bytes, &mut cursor, "reflection entry stage")?;
        if stage > 2 {
            return Err(ShaderAssemblyError(format!(
                "ShaderAsset reflection stage {stage} is unsupported"
            )));
        }
        let logical = read_utf8_string_checked(bytes, &mut cursor, "reflection logical entry")?;
        let physical = read_utf8_string_checked(bytes, &mut cursor, "reflection physical entry")?;
        if stage != *exp_stage || logical != *exp_logical || physical != *exp_physical {
            return Err(ShaderAssemblyError(
                "ShaderAsset supplemental reflection entry does not match MSL entry table".into(),
            ));
        }
        let workgroup_size = [
            read_u32_checked(bytes, &mut cursor, "reflection workgroup x")?,
            read_u32_checked(bytes, &mut cursor, "reflection workgroup y")?,
            read_u32_checked(bytes, &mut cursor, "reflection workgroup z")?,
        ];
        if workgroup_size.contains(&0) || (stage != 2 && workgroup_size != [1, 1, 1]) {
            return Err(ShaderAssemblyError(
                "ShaderAsset has invalid reflected workgroup size".into(),
            ));
        }
        let input_count =
            usize::from(read_u8_checked(bytes, &mut cursor, "reflection input count")?);
        let output_count =
            usize::from(read_u8_checked(bytes, &mut cursor, "reflection output count")?);
        validate_interface_variables(bytes, &mut cursor, input_count)?;
        validate_interface_variables(bytes, &mut cursor, output_count)?;
    }

    let binding_count = usize::from(read_u16_checked(
        bytes,
        &mut cursor,
        "reflection binding count",
    )?);
    if binding_count != bindings.len() {
        return Err(ShaderAssemblyError(
            "ShaderAsset supplemental reflection binding count does not match target 10".into(),
        ));
    }
    for &(exp_group, exp_binding, exp_kind) in bindings {
        let group = read_u8_checked(bytes, &mut cursor, "reflection binding group")?;
        let binding = read_u8_checked(bytes, &mut cursor, "reflection binding index")?;
        let array_count = read_u16_checked(bytes, &mut cursor, "reflection binding array count")?;
        let min_buffer_size =
            read_u64_checked(bytes, &mut cursor, "reflection minimum buffer size")?;
        if (group, binding) != (exp_group, exp_binding) || array_count == 0 {
            return Err(ShaderAssemblyError(
                "ShaderAsset supplemental reflection binding does not match target 10".into(),
            ));
        }
        let is_buffer = matches!(exp_kind, 0..=2);
        if is_buffer == (min_buffer_size == 0) {
            return Err(ShaderAssemblyError(
                "ShaderAsset supplemental reflection has invalid minimum buffer size".into(),
            ));
        }
    }
    if cursor != bytes.len() {
        return Err(ShaderAssemblyError(
            "ShaderAsset supplemental reflection has trailing bytes".into(),
        ));
    }
    Ok(())
}

fn validate_texture_sampler_pairs_section(payload: &[u8]) -> Result<(), ShaderAssemblyError> {
    let (&count, rest) = payload.split_first().ok_or_else(|| {
        ShaderAssemblyError("ShaderAsset texture/sampler pair section is empty".into())
    })?;
    let expected_bytes = usize::from(count)
        .checked_mul(4)
        .ok_or_else(|| ShaderAssemblyError("texture/sampler pair section length overflow".into()))?;
    if rest.len() != expected_bytes {
        return Err(ShaderAssemblyError(
            "ShaderAsset texture/sampler pair section is malformed".into(),
        ));
    }
    Ok(())
}

fn validate_entry_bindings_section(payload: &[u8]) -> Result<(), ShaderAssemblyError> {
    let mut cursor = 0usize;
    let entry_count = usize::from(read_u8_checked(payload, &mut cursor, "entry-bindings count")?);
    if entry_count == 0 {
        return Err(ShaderAssemblyError(
            "ShaderAsset entry-bindings section is empty".into(),
        ));
    }
    for _ in 0..entry_count {
        let stage = read_u8_checked(payload, &mut cursor, "entry-bindings stage")?;
        if stage > 2 {
            return Err(ShaderAssemblyError(format!(
                "ShaderAsset entry-bindings stage {stage} is unsupported"
            )));
        }
        let name = read_utf8_string_checked(payload, &mut cursor, "entry-bindings entry name")?;
        if name.is_empty() {
            return Err(ShaderAssemblyError(
                "ShaderAsset entry-bindings entry name is empty".into(),
            ));
        }
        let binding_count = usize::from(read_u8_checked(
            payload,
            &mut cursor,
            "entry-bindings binding count",
        )?);
        let binding_bytes = binding_count
            .checked_mul(2)
            .ok_or_else(|| ShaderAssemblyError("entry-bindings binding length overflow".into()))?;
        let _ = read_bytes_checked(payload, &mut cursor, binding_bytes, "entry-bindings bindings")?;
    }
    if cursor != payload.len() {
        let pair_entry_count = usize::from(read_u8_checked(
            payload,
            &mut cursor,
            "entry-bindings pair entry count",
        )?);
        if pair_entry_count != entry_count {
            return Err(ShaderAssemblyError(
                "ShaderAsset entry-bindings pair table count does not match entry count".into(),
            ));
        }
        for _ in 0..entry_count {
            let pair_count = usize::from(read_u8_checked(
                payload,
                &mut cursor,
                "entry-bindings pair count",
            )?);
            let pair_bytes = pair_count
                .checked_mul(4)
                .ok_or_else(|| ShaderAssemblyError("entry-bindings pair length overflow".into()))?;
            let _ = read_bytes_checked(payload, &mut cursor, pair_bytes, "entry-bindings pairs")?;
        }
        if cursor != payload.len() {
            return Err(ShaderAssemblyError(
                "ShaderAsset entry-bindings section has trailing bytes".into(),
            ));
        }
    }
    Ok(())
}

/// Slices an unsigned `[0u8]`-enveloped RSTB v4 shader payload (`SignedContentHeader`
/// + RSTB v4) to the variants and sections required by `profile`.
///
/// Fails closed on empty, oversized, signed (`flags & 0x80 != 0`), unsupported-flag,
/// truncated, malformed, or incomplete envelopes.
pub(crate) fn slice_enveloped_rstb_container(
    enveloped_bytes: &[u8],
    profile: RstbTargetProfile,
) -> Result<Vec<u8>, ShaderAssemblyError> {
    if enveloped_bytes.len() > MAX_RSTB_BYTES {
        return Err(ShaderAssemblyError(format!(
            "ShaderAsset envelope exceeds {MAX_RSTB_BYTES} bytes"
        )));
    }
    let (&flags, rest) = enveloped_bytes
        .split_first()
        .ok_or_else(|| ShaderAssemblyError("signed-content envelope is empty".into()))?;
    if flags & 0x80 != 0 {
        return Err(ShaderAssemblyError(
            "cannot slice a signed ShaderAsset RSTB envelope".into(),
        ));
    }
    if flags != 0 {
        return Err(ShaderAssemblyError(format!(
            "unsupported unsigned ShaderAsset envelope flags 0x{flags:02x}"
        )));
    }
    let sliced = slice_rstb_container(rest, profile)?;
    let total = sliced
        .len()
        .checked_add(1)
        .filter(|&n| n <= MAX_RSTB_BYTES)
        .ok_or_else(|| {
            ShaderAssemblyError(format!(
                "sliced ShaderAsset envelope exceeds {MAX_RSTB_BYTES} bytes"
            ))
        })?;
    let mut out = Vec::with_capacity(total);
    out.push(0);
    out.extend_from_slice(&sliced);
    Ok(out)
}

fn encode_sliced_rstb(
    variants: &[(u8, &[u8])],
    sections: &[(u8, &[u8])],
) -> Result<Vec<u8>, ShaderAssemblyError> {
    let variant_count = u8::try_from(variants.len())
        .map_err(|_| ShaderAssemblyError("RSTB variant count exceeds u8".into()))?;
    let section_count = u8::try_from(sections.len())
        .map_err(|_| ShaderAssemblyError("RSTB section count exceeds u8".into()))?;

    let mut total_size = 8usize
        .checked_add(
            variants
                .len()
                .checked_mul(9)
                .ok_or_else(|| ShaderAssemblyError("RSTB variant table size overflow".into()))?,
        )
        .ok_or_else(|| ShaderAssemblyError("RSTB container size overflow".into()))?;
    for (_, payload) in sections {
        let _ = u16::try_from(payload.len())
            .map_err(|_| ShaderAssemblyError("RSTB section payload exceeds u16".into()))?;
        total_size = total_size
            .checked_add(3)
            .and_then(|n| n.checked_add(payload.len()))
            .ok_or_else(|| ShaderAssemblyError("RSTB container size overflow".into()))?;
    }
    let mut total_blob_bytes = 0u32;
    for (_, blob) in variants {
        let blob_len = u32::try_from(blob.len())
            .map_err(|_| ShaderAssemblyError("RSTB variant blob exceeds u32".into()))?;
        total_blob_bytes = total_blob_bytes
            .checked_add(blob_len)
            .ok_or_else(|| ShaderAssemblyError("RSTB blob data exceeds u32".into()))?;
        total_size = total_size
            .checked_add(blob.len())
            .ok_or_else(|| ShaderAssemblyError("RSTB container size overflow".into()))?;
    }
    let _ = total_blob_bytes;
    if total_size > MAX_RSTB_BYTES {
        return Err(ShaderAssemblyError(format!(
            "sliced ShaderAsset RSTB exceeds {MAX_RSTB_BYTES} bytes"
        )));
    }

    let mut bytes = Vec::with_capacity(total_size);
    put_u32(&mut bytes, RSTB_MAGIC);
    put_u16(&mut bytes, RSTB_VERSION);
    bytes.push(variant_count);
    bytes.push(section_count);

    let mut running_offset = 0u32;
    for (target, blob) in variants {
        let blob_len = u32::try_from(blob.len())
            .map_err(|_| ShaderAssemblyError("RSTB variant blob exceeds u32".into()))?;
        bytes.push(*target);
        put_u32(&mut bytes, running_offset);
        put_u32(&mut bytes, blob_len);
        running_offset = running_offset
            .checked_add(blob_len)
            .ok_or_else(|| ShaderAssemblyError("RSTB blob data exceeds u32".into()))?;
    }
    for (tag, payload) in sections {
        let payload_len = u16::try_from(payload.len())
            .map_err(|_| ShaderAssemblyError("RSTB section payload exceeds u16".into()))?;
        bytes.push(*tag);
        put_u16(&mut bytes, payload_len);
        bytes.extend_from_slice(payload);
    }
    for (_, blob) in variants {
        bytes.extend_from_slice(blob);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn container_round_trips_canonical_variants_and_sections() {
        let variants = vec![
            RstbVariant {
                target: 0,
                blob: b"whole WGSL module".to_vec(),
            },
            RstbVariant {
                target: 16,
                blob: vec![1, 2, 3, 4, 5],
            },
        ];
        let sections = vec![RstbSection {
            tag: 9,
            payload: vec![6, 7, 8],
        }];

        let encoded = encode_rstb_container(&variants, &sections);
        assert_eq!(&encoded[..4], &[0x42, 0x54, 0x53, 0x52]);
        let decoded = decode_rstb_container(&encoded).expect("canonical RSTB decodes");
        assert_eq!(decoded.version, 4);
        assert_eq!(decoded.variants, variants);
        assert_eq!(decoded.sections, sections);
    }

    #[test]
    fn container_rejects_bad_magic_version_overlap_and_trailing_bytes() {
        assert!(decode_rstb_container(&[0, 0, 0, 0, 4, 0, 0, 0]).is_none());

        let mut bad_version = encode_rstb_container(&[], &[]);
        bad_version[4] = 5;
        assert!(decode_rstb_container(&bad_version).is_none());

        let mut overlapping = encode_rstb_container(
            &[
                RstbVariant {
                    target: 0,
                    blob: vec![1, 2, 3],
                },
                RstbVariant {
                    target: 16,
                    blob: vec![4, 5, 6],
                },
            ],
            &[],
        );
        overlapping[18..22].copy_from_slice(&0u32.to_le_bytes());
        assert!(decode_rstb_container(&overlapping).is_none());

        let mut trailing = encode_rstb_container(&[], &[]);
        trailing.push(0);
        assert!(decode_rstb_container(&trailing).is_none());
    }

    #[test]
    fn whole_module_container_matches_the_pinned_cpp_shape() {
        let entries = vec![
            WholeModuleEntry {
                stage: 0,
                logical: "vertex".into(),
                physical: "vertex".into(),
            },
            WholeModuleEntry {
                stage: 1,
                logical: "fragment".into(),
                physical: "fragment".into(),
            },
        ];
        let source = b"// exact authored WGSL\n";
        let encoded =
            encode_whole_module_source_container(&entries, source).expect("wire widths fit");
        let decoded = decode_whole_module_source_container(&encoded).expect("whole module decodes");
        assert_eq!(decoded.entries, entries);
        assert_eq!(decoded.source, source);
    }

    #[test]
    fn per_entry_container_matches_the_pinned_cpp_shape() {
        let entries = vec![
            PerEntrySource {
                stage: 0,
                logical: "authored_vertex".into(),
                physical: "main".into(),
                source: b"#version 300 es\nvoid main() {}\n".to_vec(),
            },
            PerEntrySource {
                stage: 1,
                logical: "authored_fragment".into(),
                physical: "main".into(),
                source: b"#version 300 es\nout vec4 color; void main() { color=vec4(1); }\n"
                    .to_vec(),
            },
        ];

        let encoded = encode_per_entry_source_container(&entries).expect("entries fit RSTB v4");
        assert_eq!(decode_per_entry_source_container(&encoded), Some(entries),);
    }

    #[test]
    fn per_entry_container_rejects_trailing_bytes_and_invalid_stages() {
        let mut encoded = encode_per_entry_source_container(&[PerEntrySource {
            stage: 0,
            logical: "vertex".into(),
            physical: "main".into(),
            source: b"void main() {}".to_vec(),
        }])
        .expect("entry fits RSTB v4");
        encoded.push(0);
        assert!(decode_per_entry_source_container(&encoded).is_none());

        encoded = vec![1, 3, 0, 0, 0, 0, 0, 0, 0];
        assert!(decode_per_entry_source_container(&encoded).is_none());
    }

    #[test]
    fn whole_module_container_rejects_every_truncated_prefix_and_trailing_byte() {
        let entries = vec![WholeModuleEntry {
            stage: 0,
            logical: "vs_main".into(),
            physical: "vs_main".into(),
        }];
        let encoded =
            encode_whole_module_source_container(&entries, b"source bytes").expect("encodes");
        for length in 0..encoded.len() {
            assert!(
                decode_whole_module_source_container(&encoded[..length]).is_none(),
                "truncated length {length} must fail",
            );
        }

        let mut trailing = encoded;
        trailing.push(0);
        assert!(decode_whole_module_source_container(&trailing).is_none());
    }

    #[test]
    fn slice_container_enforces_fail_closed_invariants() {
        use crate::shader::hooks::{ShaderGeometryKind, ShaderHookKind};
        use crate::shader::nxif::{
            Material3dFlags, ShaderInterface, ShaderReadFlags, encode_shader_interface,
        };
        use crate::shader::reflect::encode_binding_map_blob;
        use nux_ore_metal::rstb_entry_bindings::{RstbEntryBindings, encodeEntryBindings};

        fn build_metal_reflection(source_container: &[u8], binding_map: &[u8]) -> Vec<u8> {
            let mut out = vec![SUPPLEMENTAL_REFLECTION_VERSION];
            out.extend_from_slice(&Sha256::digest(source_container));
            out.extend_from_slice(&Sha256::digest(binding_map));
            out.push(2);
            for (stage, name) in [(0u8, "vs_main"), (1u8, "fs_main")] {
                out.push(stage);
                put_string(&mut out, name);
                put_string(&mut out, name);
                for wg in [1u32, 1, 1] {
                    put_u32(&mut out, wg);
                }
                out.push(0);
                out.push(0);
            }
            put_u16(&mut out, 0);
            out
        }

        let entries = vec![
            WholeModuleEntry { stage: 0, logical: "vs_main".into(), physical: "vs_main".into() },
            WholeModuleEntry { stage: 1, logical: "fs_main".into(), physical: "fs_main".into() },
        ];
        let wgsl_blob = encode_whole_module_source_container(&entries, b"wgsl").unwrap();
        let metal_blob = encode_whole_module_source_container(&entries, b"msl").unwrap();
        let spv_blob = encode_whole_module_source_container(&entries, &[0x03, 0x02, 0x23, 0x07]).unwrap();
        let glsl_blob = encode_per_entry_source_container(&[
            PerEntrySource { stage: 0, logical: "vs_main".into(), physical: "main".into(), source: b"#version 300 es\nvoid main(){}".to_vec() },
            PerEntrySource { stage: 1, logical: "fs_main".into(), physical: "main".into(), source: b"#version 300 es\nvoid main(){}".to_vec() },
        ])
        .unwrap();
        let bmap = encode_binding_map_blob(&[]);
        let metal_refl = build_metal_reflection(&metal_blob, &bmap);
        let nxif = encode_shader_interface(&ShaderInterface {
            hook_kind: ShaderHookKind::Surface,
            geometry: ShaderGeometryKind::Quad,
            reads: ShaderReadFlags::default(),
            ubo_size: 0,
            fields: Vec::new(),
            textures: Vec::new(),
            passes: Vec::new(),
            material_flags: Material3dFlags::default(),
        })
        .unwrap();
        let entry_bindings = encodeEntryBindings(&[
            RstbEntryBindings { stage: 0, name: "vs_main".into(), ..Default::default() },
            RstbEntryBindings { stage: 1, name: "fs_main".into(), ..Default::default() },
        ]);
        let base = encode_rstb_container(
            &[
                RstbVariant { target: TARGET_WGSL_SOURCE, blob: wgsl_blob.clone() },
                RstbVariant { target: TARGET_WGSL_BINDING_MAP, blob: bmap.clone() },
                RstbVariant { target: TARGET_GLSL_SOURCE, blob: glsl_blob.clone() },
                RstbVariant { target: TARGET_GLSL_BINDING_MAP, blob: bmap.clone() },
                RstbVariant { target: TARGET_GLSL_VERTEX_FIXUP, blob: vec![1, 0, 0] },
                RstbVariant { target: TARGET_GLSL_FRAGMENT_FIXUP, blob: vec![1, 0, 0] },
                RstbVariant { target: TARGET_METAL_SOURCE, blob: metal_blob.clone() },
                RstbVariant { target: TARGET_METAL_BINDING_MAP, blob: bmap.clone() },
                RstbVariant { target: TARGET_VULKAN_SPIRV_SOURCE, blob: spv_blob.clone() },
                RstbVariant { target: TARGET_VULKAN_SPIRV_BINDING_MAP, blob: bmap.clone() },
            ],
            &[
                RstbSection { tag: SECTION_TEXTURE_SAMPLER_PAIRS, payload: vec![1, 0, 1, 0, 2] },
                RstbSection { tag: kRstbEntryBindingsTag, payload: entry_bindings },
                RstbSection { tag: SECTION_SUPPLEMENTAL_REFLECTION, payload: metal_refl.clone() },
                RstbSection { tag: SECTION_NUX_INTERFACE, payload: nxif },
            ],
        );
        let mut env = vec![0u8];
        env.extend_from_slice(&base);

        // Profile round-trip and canonical All identity.
        assert_eq!(RstbTargetProfile::parse_name("all"), Some(RstbTargetProfile::All));
        assert_eq!(RstbTargetProfile::parse_name("apple"), Some(RstbTargetProfile::AppleMetal));
        assert_eq!(RstbTargetProfile::parse_name("android"), Some(RstbTargetProfile::AndroidVulkan));
        assert_eq!(RstbTargetProfile::parse_name("web"), Some(RstbTargetProfile::Web));
        assert_eq!(RstbTargetProfile::parse_name("invalid"), None);
        assert_eq!(slice_enveloped_rstb_container(&env, RstbTargetProfile::All).unwrap(), env);

        // Oversized, empty, bad flags, signed, truncated, trailing, duplicate target, aliased offset.
        assert!(slice_enveloped_rstb_container(&[], RstbTargetProfile::All).is_err());
        assert!(slice_enveloped_rstb_container(&base, RstbTargetProfile::All).is_err());
        let oversized = vec![0u8; MAX_RSTB_BYTES + 1];
        assert!(slice_enveloped_rstb_container(&oversized, RstbTargetProfile::All).is_err());
        assert!(slice_rstb_container(&oversized, RstbTargetProfile::All).is_err());

        let mut nonzero_flags = env.clone();
        nonzero_flags[0] = 0x02;
        assert!(slice_enveloped_rstb_container(&nonzero_flags, RstbTargetProfile::All).is_err());

        let mut signed = vec![0x80];
        signed.extend(std::iter::repeat_n(0xCC, 64));
        signed.extend_from_slice(&base);
        assert!(slice_enveloped_rstb_container(&signed, RstbTargetProfile::All).is_err());

        for len in 0..env.len() {
            assert!(slice_enveloped_rstb_container(&env[..len], RstbTargetProfile::AppleMetal).is_err());
        }

        let mut trailing = env.clone();
        trailing.push(0);
        assert!(slice_enveloped_rstb_container(&trailing, RstbTargetProfile::All).is_err());

        let dup_target = encode_rstb_container(
            &[
                RstbVariant { target: TARGET_METAL_SOURCE, blob: metal_blob.clone() },
                RstbVariant { target: TARGET_METAL_SOURCE, blob: metal_blob.clone() },
            ],
            &[],
        );
        assert!(slice_rstb_container(&dup_target, RstbTargetProfile::All).is_err());

        let mut aliased = encode_rstb_container(
            &[
                RstbVariant { target: TARGET_METAL_SOURCE, blob: metal_blob.clone() },
                RstbVariant { target: TARGET_METAL_BINDING_MAP, blob: bmap.clone() },
            ],
            &[RstbSection { tag: SECTION_SUPPLEMENTAL_REFLECTION, payload: metal_refl.clone() }],
        );
        aliased[18..22].copy_from_slice(&0u32.to_le_bytes());
        assert!(slice_rstb_container(&aliased, RstbTargetProfile::AppleMetal).is_err());

        // Header-only, empty-variant, sidecar-only, and incomplete multi-backend containers fail closed even for All.
        let header_only = encode_rstb_container(&[], &[]);
        assert!(slice_rstb_container(&header_only, RstbTargetProfile::All).is_err());
        let mut header_only_env = vec![0u8];
        header_only_env.extend_from_slice(&header_only);
        assert!(slice_enveloped_rstb_container(&header_only_env, RstbTargetProfile::All).is_err());
        let empty_only = encode_rstb_container(
            &[RstbVariant { target: TARGET_WGSL_SOURCE, blob: Vec::new() }],
            &[],
        );
        assert!(slice_rstb_container(&empty_only, RstbTargetProfile::All).is_err());
        let sidecar_only = encode_rstb_container(
            &[RstbVariant { target: TARGET_WGSL_BINDING_MAP, blob: bmap.clone() }],
            &[],
        );
        assert!(slice_rstb_container(&sidecar_only, RstbTargetProfile::All).is_err());
        let source_without_map = encode_rstb_container(
            &[RstbVariant { target: TARGET_WGSL_SOURCE, blob: wgsl_blob.clone() }],
            &[],
        );
        assert!(slice_rstb_container(&source_without_map, RstbTargetProfile::All).is_err());
        let metal_without_refl_all = encode_rstb_container(
            &[
                RstbVariant { target: TARGET_WGSL_SOURCE, blob: wgsl_blob.clone() },
                RstbVariant { target: TARGET_WGSL_BINDING_MAP, blob: bmap.clone() },
                RstbVariant { target: TARGET_METAL_SOURCE, blob: metal_blob.clone() },
                RstbVariant { target: TARGET_METAL_BINDING_MAP, blob: bmap.clone() },
            ],
            &[],
        );
        assert!(slice_rstb_container(&metal_without_refl_all, RstbTargetProfile::All).is_err());

        // Corrupted retained payloads fail closed (binding-map version, NXIF magic, invalid UTF-8 /
        // empty entry name, bad GL fixup, bad Metal reflection digest, malformed pairs/entry-bindings).
        let mut bad_bmap = bmap.clone();
        bad_bmap[0] = 99;
        let bad_bmap_rstb = encode_rstb_container(
            &[
                RstbVariant { target: TARGET_WGSL_SOURCE, blob: wgsl_blob.clone() },
                RstbVariant { target: TARGET_WGSL_BINDING_MAP, blob: bad_bmap },
            ],
            &[],
        );
        assert!(slice_rstb_container(&bad_bmap_rstb, RstbTargetProfile::All).is_err());

        let bad_nxif_rstb = encode_rstb_container(
            &[
                RstbVariant { target: TARGET_WGSL_SOURCE, blob: wgsl_blob.clone() },
                RstbVariant { target: TARGET_WGSL_BINDING_MAP, blob: bmap.clone() },
            ],
            &[RstbSection { tag: SECTION_NUX_INTERFACE, payload: b"NOPE".to_vec() }],
        );
        assert!(slice_rstb_container(&bad_nxif_rstb, RstbTargetProfile::All).is_err());

        let mut bad_utf8_wgsl = vec![1u8, 0u8];
        put_u16(&mut bad_utf8_wgsl, 2);
        bad_utf8_wgsl.extend_from_slice(&[0xff, 0xfe]);
        put_string(&mut bad_utf8_wgsl, "vs_main");
        put_u32(&mut bad_utf8_wgsl, 4);
        bad_utf8_wgsl.extend_from_slice(b"wgsl");
        let bad_utf8_rstb = encode_rstb_container(
            &[
                RstbVariant { target: TARGET_WGSL_SOURCE, blob: bad_utf8_wgsl },
                RstbVariant { target: TARGET_WGSL_BINDING_MAP, blob: bmap.clone() },
            ],
            &[],
        );
        assert!(slice_rstb_container(&bad_utf8_rstb, RstbTargetProfile::All).is_err());

        let empty_name_wgsl = encode_whole_module_source_container(
            &[WholeModuleEntry { stage: 0, logical: String::new(), physical: "vs_main".into() }],
            b"wgsl",
        )
        .unwrap();
        let empty_name_rstb = encode_rstb_container(
            &[
                RstbVariant { target: TARGET_WGSL_SOURCE, blob: empty_name_wgsl },
                RstbVariant { target: TARGET_WGSL_BINDING_MAP, blob: bmap.clone() },
            ],
            &[],
        );
        assert!(slice_rstb_container(&empty_name_rstb, RstbTargetProfile::All).is_err());

        let bad_fixup_rstb = encode_rstb_container(
            &[
                RstbVariant { target: TARGET_WGSL_SOURCE, blob: wgsl_blob.clone() },
                RstbVariant { target: TARGET_WGSL_BINDING_MAP, blob: bmap.clone() },
                RstbVariant { target: TARGET_GLSL_SOURCE, blob: glsl_blob },
                RstbVariant { target: TARGET_GLSL_BINDING_MAP, blob: bmap.clone() },
                RstbVariant { target: TARGET_GLSL_VERTEX_FIXUP, blob: vec![9, 0, 0] },
                RstbVariant { target: TARGET_GLSL_FRAGMENT_FIXUP, blob: vec![1, 0, 0] },
            ],
            &[],
        );
        assert!(slice_rstb_container(&bad_fixup_rstb, RstbTargetProfile::Web).is_err());

        let mut bad_refl = metal_refl.clone();
        bad_refl[1] ^= 0xff;
        let bad_refl_rstb = encode_rstb_container(
            &[
                RstbVariant { target: TARGET_METAL_SOURCE, blob: metal_blob.clone() },
                RstbVariant { target: TARGET_METAL_BINDING_MAP, blob: bmap.clone() },
            ],
            &[RstbSection { tag: SECTION_SUPPLEMENTAL_REFLECTION, payload: bad_refl }],
        );
        assert!(slice_rstb_container(&bad_refl_rstb, RstbTargetProfile::AppleMetal).is_err());

        let bad_pairs_rstb = encode_rstb_container(
            &[
                RstbVariant { target: TARGET_WGSL_SOURCE, blob: wgsl_blob.clone() },
                RstbVariant { target: TARGET_WGSL_BINDING_MAP, blob: bmap.clone() },
            ],
            &[RstbSection { tag: SECTION_TEXTURE_SAMPLER_PAIRS, payload: vec![1, 0, 1] }],
        );
        assert!(slice_rstb_container(&bad_pairs_rstb, RstbTargetProfile::All).is_err());

        let bad_eb_rstb = encode_rstb_container(
            &[
                RstbVariant { target: TARGET_WGSL_SOURCE, blob: wgsl_blob },
                RstbVariant { target: TARGET_WGSL_BINDING_MAP, blob: bmap.clone() },
            ],
            &[RstbSection { tag: kRstbEntryBindingsTag, payload: vec![1, 0, 0] }],
        );
        assert!(slice_rstb_container(&bad_eb_rstb, RstbTargetProfile::All).is_err());

        // Oversized (> MAX_SHADER_MODULE_BYTES) retained module fails closed under All,
        // while slicing to compact valid Metal/Vulkan drops the oversized WGSL cleanly.
        let oversized_wgsl =
            encode_whole_module_source_container(&entries, &vec![b' '; MAX_SHADER_MODULE_BYTES + 1])
                .unwrap();
        let oversized_wgsl_rstb = encode_rstb_container(
            &[
                RstbVariant { target: TARGET_WGSL_SOURCE, blob: oversized_wgsl },
                RstbVariant { target: TARGET_WGSL_BINDING_MAP, blob: bmap.clone() },
                RstbVariant { target: TARGET_METAL_SOURCE, blob: metal_blob.clone() },
                RstbVariant { target: TARGET_METAL_BINDING_MAP, blob: bmap.clone() },
                RstbVariant { target: TARGET_VULKAN_SPIRV_SOURCE, blob: spv_blob },
                RstbVariant { target: TARGET_VULKAN_SPIRV_BINDING_MAP, blob: bmap.clone() },
            ],
            &[RstbSection { tag: SECTION_SUPPLEMENTAL_REFLECTION, payload: metal_refl.clone() }],
        );
        assert!(slice_rstb_container(&oversized_wgsl_rstb, RstbTargetProfile::All).is_err());
        assert!(slice_rstb_container(&oversized_wgsl_rstb, RstbTargetProfile::AppleMetal).is_ok());
        assert!(slice_rstb_container(&oversized_wgsl_rstb, RstbTargetProfile::AndroidVulkan).is_ok());

        // A bare RSTB at exactly MAX_RSTB_BYTES slices cleanly to a small AppleMetal payload.
        let header_and_fixed = 8 + 27 + 3 + metal_refl.len() + metal_blob.len() + bmap.len();
        let filler_len = MAX_RSTB_BYTES - header_and_fixed;
        let max_bare = encode_rstb_container(
            &[
                RstbVariant { target: TARGET_WGSL_SOURCE, blob: vec![b'x'; filler_len] },
                RstbVariant { target: TARGET_METAL_SOURCE, blob: metal_blob },
                RstbVariant { target: TARGET_METAL_BINDING_MAP, blob: bmap },
            ],
            &[RstbSection { tag: SECTION_SUPPLEMENTAL_REFLECTION, payload: metal_refl }],
        );
        assert_eq!(max_bare.len(), MAX_RSTB_BYTES);
        let sliced_metal = slice_rstb_container(&max_bare, RstbTargetProfile::AppleMetal)
            .expect("MAX_RSTB_BYTES bare container must slice to compact Metal payload");
        assert!(sliced_metal.len() < 256);
    }
}
