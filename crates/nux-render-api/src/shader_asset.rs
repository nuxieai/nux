//! Bounded decoder for the RSTB v4 payload of a Rive `ShaderAsset`.
//!
//! The native shader types, [`GpuCanvasAppleMetalShader`] and
//! [`GpuCanvasVulkanSpirVShader`], are built only here, by
//! [`GpuCanvasAppleMetalShader::decode`] and
//! [`GpuCanvasVulkanSpirVShader::decode`]. Each hashes the exact artifact
//! bytes, checks them against a [`GpuCanvasShaderProvenance`], and reads
//! every part it holds out of those bytes. A value of either type is
//! therefore proof that its code and metadata are the selected targets of
//! one trusted artifact, which is what the backends' unchecked native module
//! creation relies on.
//!
//! The WebGPU and WebGL2 decoders are here too, shared with the scripting
//! host, which reads those targets through the runtime's own index.

use std::sync::Arc;

use sha2::{Digest, Sha256};

use crate::{
    GpuCanvasAppleMetalShader, GpuCanvasShader, GpuCanvasShaderBinding,
    GpuCanvasShaderBindingReflection, GpuCanvasShaderBuiltin, GpuCanvasShaderEntry,
    GpuCanvasShaderEntryReflection, GpuCanvasShaderInterfaceBinding, GpuCanvasShaderInterfaceType,
    GpuCanvasShaderInterfaceVariable, GpuCanvasShaderInterpolation, GpuCanvasShaderProvenance,
    GpuCanvasShaderResourceKind, GpuCanvasShaderSampling, GpuCanvasShaderStage,
    GpuCanvasShaderTextureSampleType, GpuCanvasShaderTextureSamplerPair,
    GpuCanvasShaderTextureViewDimension, GpuCanvasVulkanSpirVShader,
};

pub const RSTB_MAGIC: u32 = 0x5253_5442;
pub const RSTB_VERSION: u16 = 4;
pub const WGSL_SOURCE_TARGET: u8 = 0;
pub const WGSL_BINDING_MAP_TARGET: u8 = 16;
pub const WEBGL2_SOURCE_TARGET: u8 = 1;
pub const WEBGL2_BINDING_MAP_TARGET: u8 = 11;
pub const WEBGL2_VERTEX_FIXUP_TARGET: u8 = 14;
pub const WEBGL2_FRAGMENT_FIXUP_TARGET: u8 = 15;
pub const VULKAN_SPIRV_SOURCE_TARGET: u8 = 5;
pub const VULKAN_SPIRV_BINDING_MAP_TARGET: u8 = 13;
pub const APPLE_METAL_SOURCE_TARGET: u8 = 2;
pub const APPLE_METAL_BINDING_MAP_TARGET: u8 = 10;
pub const TEXTURE_SAMPLER_PAIR_SECTION: u8 = 1;
pub const ENTRY_BINDINGS_SECTION: u8 = 2;
pub const SUPPLEMENTAL_REFLECTION_SECTION: u8 = 128;
pub const SUPPLEMENTAL_REFLECTION_VERSION: u8 = 1;
pub const NUX_INTERFACE_SECTION: u8 = crate::nxif::NUX_INTERFACE_SECTION;
/// Largest RSTB table the host accepts.
pub const MAX_RSTB_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_SHADER_MODULE_BYTES: usize = 1024 * 1024;
const BINDING_MAP_BLOB_VERSION: u8 = 3;
const BINDING_MAP_ALLOCATOR_VERSION: u8 = 2;
const BINDING_MAP_ENTRY_WIRE_SIZE: usize = 18;
const BINDING_MAP_LEGACY_ENTRY_WIRE_SIZE: usize = 14;
const BINDING_MAP_ABSENT: u16 = u16::MAX;
/// Signature bytes after a signed envelope's flags byte.
const ENVELOPE_SIGNATURE_BYTES: usize = 64;

/// Why a `ShaderAsset` payload did not decode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShaderAssetError(String);

impl ShaderAssetError {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl std::fmt::Display for ShaderAssetError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for ShaderAssetError {}

type Result<T> = std::result::Result<T, ShaderAssetError>;
type CursorResult<T> = std::result::Result<T, ()>;

#[cold]
#[inline(never)]
fn asset_err_str(msg: &str) -> ShaderAssetError {
    ShaderAssetError::new(msg)
}

#[cold]
#[inline(never)]
fn asset_err_fmt(args: std::fmt::Arguments<'_>) -> ShaderAssetError {
    ShaderAssetError::new(std::fmt::format(args))
}

#[cold]
#[inline(never)]
fn rstb_malformed() -> ShaderAssetError {
    ShaderAssetError::new("ShaderAsset RSTB table is malformed")
}

/// The RSTB v4 table inside one signed-content envelope (`[flags:1]
/// [signature:64 if signed] [content]`), read exactly as the runtime's
/// `ShaderAsset::index` reads it: the last descriptor of a target wins, and
/// only the winning descriptors must lie inside the blob data;
/// texture/sampler pair sections add up; the last entry-bindings section
/// wins. A second supplemental-reflection section is malformed.
pub struct RstbIndex<'a> {
    variants: Vec<(u8, &'a [u8])>,
    texture_sampler_pairs: Vec<GpuCanvasShaderTextureSamplerPair>,
    entry_bindings: &'a [u8],
    supplemental_reflection: Option<&'a [u8]>,
    nux_interface: Option<&'a [u8]>,
}

impl<'a> RstbIndex<'a> {
    /// Reads the table of the envelope `artifact`.
    pub fn parse(artifact: &'a [u8]) -> Result<Self> {
        let (&flags, rest) = artifact
            .split_first()
            .ok_or_else(|| asset_err_str("signed-content envelope is empty"))?;
        let content = if flags & 0x80 == 0 {
            rest
        } else {
            rest.get(ENVELOPE_SIGNATURE_BYTES..).ok_or_else(|| {
                asset_err_str("signed-content envelope truncated before signature end")
            })?
        };
        let mut cursor = Cursor::new_malformed(content);
        let res = Self::parse_inner(&mut cursor);
        cursor.finish(res)
    }

    fn parse_inner(cursor: &mut Cursor<'a>) -> CursorResult<Self> {
        if cursor.read_u32("header")? != RSTB_MAGIC || cursor.read_u16("header")? != RSTB_VERSION {
            return cursor.fail_malformed();
        }
        let variant_count = cursor.read_u8("header")?;
        let section_count = cursor.read_u8("header")?;
        let mut descriptors: Vec<(u8, (u32, u32))> = Vec::with_capacity(usize::from(variant_count));
        for _ in 0..variant_count {
            let target = cursor.read_u8("variant")?;
            let offset = cursor.read_u32("variant")?;
            let size = cursor.read_u32("variant")?;
            if let Some(slot) = descriptors.iter_mut().find(|(t, _)| *t == target) {
                slot.1 = (offset, size);
            } else {
                descriptors.push((target, (offset, size)));
            }
        }
        let mut texture_sampler_pairs = Vec::new();
        let mut entry_bindings: &[u8] = &[];
        let mut supplemental_reflection = None;
        let mut nux_interface = None;
        for _ in 0..section_count {
            let tag = cursor.read_u8("section")?;
            let length = usize::from(cursor.read_u16("section")?);
            let data = cursor.read_bytes(length, "section")?;
            match tag {
                TEXTURE_SAMPLER_PAIR_SECTION => {
                    if let Some((&count, pairs)) = data.split_first() {
                        // A section too short for its count is skipped whole.
                        if let Some(pairs) = pairs.get(..usize::from(count) * 4) {
                            texture_sampler_pairs.extend(
                                pairs
                                    .chunks_exact(4)
                                    .filter_map(|pair| <[u8; 4]>::try_from(pair).ok())
                                    .map(
                                        |[
                                            texture_group,
                                            texture_binding,
                                            sampler_group,
                                            sampler_binding,
                                        ]| {
                                            GpuCanvasShaderTextureSamplerPair {
                                                texture_group,
                                                texture_binding,
                                                sampler_group,
                                                sampler_binding,
                                            }
                                        },
                                    ),
                            );
                        }
                    }
                }
                ENTRY_BINDINGS_SECTION if !data.is_empty() => entry_bindings = data,
                SUPPLEMENTAL_REFLECTION_SECTION => {
                    if supplemental_reflection.replace(data).is_some() {
                        return cursor.fail_str("duplicate supplemental reflection sections");
                    }
                }
                NUX_INTERFACE_SECTION => {
                    if nux_interface.replace(data).is_some() {
                        return cursor.fail_str("duplicate NXIF sections");
                    }
                }
                _ => {}
            }
        }
        let blob_data = cursor.rest;
        let mut variants = Vec::with_capacity(descriptors.len());
        for (target, (offset, size)) in descriptors {
            let Ok(start) = usize::try_from(offset) else {
                return cursor.fail_malformed();
            };
            let Ok(size) = usize::try_from(size) else {
                return cursor.fail_malformed();
            };
            let Some(bytes) = blob_data.get(start..).and_then(|tail| tail.get(..size)) else {
                return cursor.fail_malformed();
            };
            variants.push((target, bytes));
        }
        Ok(Self {
            variants,
            texture_sampler_pairs,
            entry_bindings,
            supplemental_reflection,
            nux_interface,
        })
    }

    /// The bytes of `target`; `None` when it is absent or empty.
    pub fn variant(&self, target: u8) -> Option<&'a [u8]> {
        self.variants
            .iter()
            .find(|(t, _)| *t == target)
            .map(|&(_, bytes)| bytes)
            .filter(|bytes| !bytes.is_empty())
    }

    pub fn texture_sampler_pairs(&self) -> &[GpuCanvasShaderTextureSamplerPair] {
        &self.texture_sampler_pairs
    }

    pub fn entry_bindings(&self) -> &'a [u8] {
        self.entry_bindings
    }

    pub fn supplemental_reflection(&self) -> Option<&'a [u8]> {
        self.supplemental_reflection
    }

    /// Raw bytes of the private `NXIF` section (`tag = 129`), when present.
    pub fn nux_interface_bytes(&self) -> Option<&'a [u8]> {
        self.nux_interface
    }

    /// Decodes the `NXIF` section (`tag = 129`), returning `Ok(None)` when absent.
    pub fn decode_nux_interface(&self) -> Result<Option<crate::ShaderInterface>> {
        self.nux_interface
            .map(crate::decode_shader_interface)
            .transpose()
    }
}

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
                matches!(
                    target,
                    APPLE_METAL_SOURCE_TARGET | APPLE_METAL_BINDING_MAP_TARGET
                )
            }
            Self::AndroidVulkan => {
                matches!(
                    target,
                    VULKAN_SPIRV_SOURCE_TARGET | VULKAN_SPIRV_BINDING_MAP_TARGET
                )
            }
            Self::Web => matches!(
                target,
                WGSL_SOURCE_TARGET
                    | WGSL_BINDING_MAP_TARGET
                    | WEBGL2_SOURCE_TARGET
                    | WEBGL2_BINDING_MAP_TARGET
                    | WEBGL2_VERTEX_FIXUP_TARGET
                    | WEBGL2_FRAGMENT_FIXUP_TARGET
            ),
        }
    }

    /// Variant targets that must be present and non-empty when slicing for this profile.
    pub const fn required_variants(self) -> &'static [u8] {
        match self {
            Self::All => &[],
            Self::AppleMetal => &[APPLE_METAL_SOURCE_TARGET, APPLE_METAL_BINDING_MAP_TARGET],
            Self::AndroidVulkan => &[VULKAN_SPIRV_SOURCE_TARGET, VULKAN_SPIRV_BINDING_MAP_TARGET],
            Self::Web => &[
                WGSL_SOURCE_TARGET,
                WGSL_BINDING_MAP_TARGET,
                WEBGL2_SOURCE_TARGET,
                WEBGL2_BINDING_MAP_TARGET,
                WEBGL2_VERTEX_FIXUP_TARGET,
                WEBGL2_FRAGMENT_FIXUP_TARGET,
            ],
        }
    }

    /// Whether RSTB v4 metadata section `tag` is retained by this profile.
    pub const fn retains_section(self, tag: u8) -> bool {
        match self {
            Self::All => true,
            Self::AppleMetal => matches!(
                tag,
                TEXTURE_SAMPLER_PAIR_SECTION
                    | ENTRY_BINDINGS_SECTION
                    | SUPPLEMENTAL_REFLECTION_SECTION
                    | NUX_INTERFACE_SECTION
            ),
            Self::AndroidVulkan | Self::Web => matches!(
                tag,
                TEXTURE_SAMPLER_PAIR_SECTION | ENTRY_BINDINGS_SECTION | NUX_INTERFACE_SECTION
            ),
        }
    }

    /// Metadata section tags that must be present and non-empty when slicing for this profile.
    pub const fn required_sections(self) -> &'static [u8] {
        match self {
            Self::AppleMetal => &[SUPPLEMENTAL_REFLECTION_SECTION],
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
    type Err = ShaderAssetError;

    fn from_str(s: &str) -> Result<Self> {
        Self::parse_name(s).ok_or_else(|| {
            ShaderAssetError::new(format!(
                "unknown RSTB target profile `{s}` (expected `all`, `apple`, `android`, or `web`)"
            ))
        })
    }
}

/// Slices a bare canonical RSTB v4 container to the variants and metadata
/// sections required by `profile`.
///
/// Fails closed on oversized, truncated, malformed, non-canonically packed,
/// duplicate-target, or incomplete inputs (including when any variant or
/// section required by `profile` is missing or empty).
pub fn slice_rstb(rstb_bytes: &[u8], profile: RstbTargetProfile) -> Result<Vec<u8>> {
    if rstb_bytes.len() > MAX_RSTB_BYTES {
        return Err(asset_err_fmt(format_args!(
            "ShaderAsset RSTB exceeds {MAX_RSTB_BYTES} bytes"
        )));
    }
    let mut cursor = Cursor::new_malformed(rstb_bytes);
    let (kept_variants, kept_sections, complete_mask) = {
        let res = parse_slice_rstb_header(&mut cursor, profile);
        cursor.finish(res)?
    };
    let (webgpu_complete, webgl2_complete, metal_complete, vulkan_complete) = complete_mask;

    validate_retained_payloads(
        &kept_variants,
        &kept_sections,
        webgpu_complete,
        webgl2_complete,
        metal_complete,
        vulkan_complete,
    )?;

    encode_canonical_rstb(&kept_variants, &kept_sections)
}

#[allow(clippy::type_complexity)]
fn parse_slice_rstb_header<'a>(
    cursor: &mut Cursor<'a>,
    profile: RstbTargetProfile,
) -> CursorResult<(
    Vec<(u8, &'a [u8])>,
    Vec<(u8, &'a [u8])>,
    (bool, bool, bool, bool),
)> {
    if cursor.read_u32("header")? != RSTB_MAGIC || cursor.read_u16("header")? != RSTB_VERSION {
        return cursor.fail_malformed();
    }
    let variant_count = usize::from(cursor.read_u8("header")?);
    let section_count = usize::from(cursor.read_u8("header")?);

    let mut descriptors = Vec::with_capacity(variant_count);
    let mut seen_targets = [false; 256];
    for _ in 0..variant_count {
        let target = cursor.read_u8("variant")?;
        if let Some(seen) = seen_targets.get_mut(usize::from(target)) {
            if *seen {
                return cursor.fail_fmt(format_args!(
                    "ShaderAsset RSTB contains duplicate variant target {target}"
                ));
            }
            *seen = true;
        }
        let offset = cursor.read_u32("variant")?;
        let size = cursor.read_u32("variant")?;
        descriptors.push((target, offset, size));
    }

    let mut parsed_sections = Vec::with_capacity(section_count);
    let mut seen_supplemental = false;
    let mut seen_nxif = false;
    for _ in 0..section_count {
        let tag = cursor.read_u8("section")?;
        let length = usize::from(cursor.read_u16("section")?);
        let payload = cursor.read_bytes(length, "section")?;
        if tag == SUPPLEMENTAL_REFLECTION_SECTION {
            if seen_supplemental {
                return cursor.fail_str("duplicate supplemental reflection sections");
            }
            seen_supplemental = true;
        } else if tag == NUX_INTERFACE_SECTION {
            if seen_nxif {
                return cursor.fail_str("duplicate NXIF sections");
            }
            seen_nxif = true;
        }
        parsed_sections.push((tag, payload));
    }

    let blob_data = cursor.rest;
    let mut expected_offset = 0usize;
    let mut kept_variants: Vec<(u8, &'a [u8])> = Vec::with_capacity(variant_count);
    for (target, offset, size) in descriptors {
        let Ok(offset) = usize::try_from(offset) else {
            return cursor.fail_malformed();
        };
        let Ok(size) = usize::try_from(size) else {
            return cursor.fail_malformed();
        };
        if offset != expected_offset {
            return cursor.fail_str("ShaderAsset RSTB variant blobs are not canonically packed");
        }
        let Some(end) = expected_offset.checked_add(size) else {
            return cursor.fail_malformed();
        };
        let Some(blob) = blob_data.get(offset..end) else {
            return cursor.fail_malformed();
        };
        expected_offset = end;
        if profile.retains_variant(target) {
            kept_variants.push((target, blob));
        }
    }
    if expected_offset != blob_data.len() {
        return cursor.fail_str("ShaderAsset RSTB has trailing bytes after variant blobs");
    }

    let kept_sections: Vec<(u8, &'a [u8])> = parsed_sections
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
        has_raw_variant(WGSL_SOURCE_TARGET) || has_raw_variant(WGSL_BINDING_MAP_TARGET);
    let webgpu_complete = has_variant(WGSL_SOURCE_TARGET) && has_variant(WGSL_BINDING_MAP_TARGET);
    if has_any_webgpu && !webgpu_complete {
        return cursor
            .fail_str("ShaderAsset RSTB contains an incomplete WebGPU backend target set");
    }

    let has_any_webgl2 = has_raw_variant(WEBGL2_SOURCE_TARGET)
        || has_raw_variant(WEBGL2_BINDING_MAP_TARGET)
        || has_raw_variant(WEBGL2_VERTEX_FIXUP_TARGET)
        || has_raw_variant(WEBGL2_FRAGMENT_FIXUP_TARGET);
    let webgl2_complete = has_variant(WEBGL2_SOURCE_TARGET)
        && has_variant(WEBGL2_BINDING_MAP_TARGET)
        && has_variant(WEBGL2_VERTEX_FIXUP_TARGET)
        && has_variant(WEBGL2_FRAGMENT_FIXUP_TARGET);
    if has_any_webgl2 && !webgl2_complete {
        return cursor
            .fail_str("ShaderAsset RSTB contains an incomplete WebGL2 backend target set");
    }

    let has_any_metal = has_raw_variant(APPLE_METAL_SOURCE_TARGET)
        || has_raw_variant(APPLE_METAL_BINDING_MAP_TARGET)
        || has_raw_section(SUPPLEMENTAL_REFLECTION_SECTION);
    let metal_complete = has_variant(APPLE_METAL_SOURCE_TARGET)
        && has_variant(APPLE_METAL_BINDING_MAP_TARGET)
        && has_section(SUPPLEMENTAL_REFLECTION_SECTION);
    if has_any_metal && !metal_complete {
        return cursor
            .fail_str("ShaderAsset RSTB contains an incomplete Apple Metal backend target set");
    }

    let has_any_vulkan = has_raw_variant(VULKAN_SPIRV_SOURCE_TARGET)
        || has_raw_variant(VULKAN_SPIRV_BINDING_MAP_TARGET);
    let vulkan_complete =
        has_variant(VULKAN_SPIRV_SOURCE_TARGET) && has_variant(VULKAN_SPIRV_BINDING_MAP_TARGET);
    if has_any_vulkan && !vulkan_complete {
        return cursor
            .fail_str("ShaderAsset RSTB contains an incomplete Vulkan SPIR-V backend target set");
    }

    if !(webgpu_complete || webgl2_complete || metal_complete || vulkan_complete) {
        return cursor.fail_str("ShaderAsset RSTB contains no complete usable backend target");
    }

    for &required in profile.required_variants() {
        if !has_variant(required) {
            return cursor.fail_fmt(format_args!(
                "ShaderAsset RSTB is missing required {profile} variant target {required}"
            ));
        }
    }
    for &required in profile.required_sections() {
        if !has_section(required) {
            return cursor.fail_fmt(format_args!(
                "ShaderAsset RSTB is missing required {profile} section tag {required}"
            ));
        }
    }

    Ok((
        kept_variants,
        kept_sections,
        (
            webgpu_complete,
            webgl2_complete,
            metal_complete,
            vulkan_complete,
        ),
    ))
}

fn validate_retained_payloads(
    kept_variants: &[(u8, &[u8])],
    kept_sections: &[(u8, &[u8])],
    webgpu_complete: bool,
    webgl2_complete: bool,
    metal_complete: bool,
    vulkan_complete: bool,
) -> Result<()> {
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
        let wgsl_src = variant_blob(WGSL_SOURCE_TARGET)
            .ok_or_else(|| ShaderAssetError::new("ShaderAsset RSTB missing WebGPU WGSL source"))?;
        let wgsl_map = variant_blob(WGSL_BINDING_MAP_TARGET)
            .ok_or_else(|| ShaderAssetError::new("ShaderAsset RSTB missing WebGPU binding map"))?;
        let _ = validate_whole_module_container(WGSL_SOURCE_TARGET, wgsl_src, true)?;
        let _ = validate_binding_map_payload(WGSL_BINDING_MAP_TARGET, wgsl_map)?;
    }

    if webgl2_complete {
        let glsl_src = variant_blob(WEBGL2_SOURCE_TARGET)
            .ok_or_else(|| ShaderAssetError::new("ShaderAsset RSTB missing WebGL2 GLSL source"))?;
        let glsl_map = variant_blob(WEBGL2_BINDING_MAP_TARGET)
            .ok_or_else(|| ShaderAssetError::new("ShaderAsset RSTB missing WebGL2 binding map"))?;
        let glsl_vs_fixup = variant_blob(WEBGL2_VERTEX_FIXUP_TARGET)
            .ok_or_else(|| ShaderAssetError::new("ShaderAsset RSTB missing WebGL2 vertex fixup"))?;
        let glsl_fs_fixup = variant_blob(WEBGL2_FRAGMENT_FIXUP_TARGET).ok_or_else(|| {
            ShaderAssetError::new("ShaderAsset RSTB missing WebGL2 fragment fixup")
        })?;
        let _ = decode_per_entry_glsl("<slice>", glsl_src)?;
        let _ = validate_binding_map_payload(WEBGL2_BINDING_MAP_TARGET, glsl_map)?;
        validate_gl_fixup("<slice>", "vertex", glsl_vs_fixup)?;
        validate_gl_fixup("<slice>", "fragment", glsl_fs_fixup)?;
    }

    if metal_complete {
        let metal_src = variant_blob(APPLE_METAL_SOURCE_TARGET).ok_or_else(|| {
            ShaderAssetError::new("ShaderAsset RSTB missing Apple Metal MSL source")
        })?;
        let metal_map = variant_blob(APPLE_METAL_BINDING_MAP_TARGET).ok_or_else(|| {
            ShaderAssetError::new("ShaderAsset RSTB missing Apple Metal binding map")
        })?;
        let reflection = section_payload(SUPPLEMENTAL_REFLECTION_SECTION).ok_or_else(|| {
            ShaderAssetError::new("ShaderAsset RSTB missing Apple Metal supplemental reflection")
        })?;
        let entries = validate_whole_module_container(APPLE_METAL_SOURCE_TARGET, metal_src, true)?;
        let bindings = validate_binding_map_payload(APPLE_METAL_BINDING_MAP_TARGET, metal_map)?;
        let _ = decode_supplemental_reflection(
            "<slice>", reflection, metal_src, metal_map, &entries, &bindings,
        )?;
    }

    if vulkan_complete {
        let spirv_src = variant_blob(VULKAN_SPIRV_SOURCE_TARGET).ok_or_else(|| {
            ShaderAssetError::new("ShaderAsset RSTB missing Vulkan SPIR-V source")
        })?;
        let spirv_map = variant_blob(VULKAN_SPIRV_BINDING_MAP_TARGET).ok_or_else(|| {
            ShaderAssetError::new("ShaderAsset RSTB missing Vulkan SPIR-V binding map")
        })?;
        let _ = validate_whole_module_container(VULKAN_SPIRV_SOURCE_TARGET, spirv_src, false)?;
        let _ = validate_binding_map_payload(VULKAN_SPIRV_BINDING_MAP_TARGET, spirv_map)?;
    }

    for &(tag, payload) in kept_sections {
        match tag {
            NUX_INTERFACE_SECTION => {
                let _ = crate::decode_shader_interface(payload)?;
            }
            TEXTURE_SAMPLER_PAIR_SECTION => {
                validate_texture_sampler_pairs_section(payload)?;
            }
            ENTRY_BINDINGS_SECTION => {
                validate_entry_bindings_section(payload)?;
            }
            SUPPLEMENTAL_REFLECTION_SECTION => {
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
) -> Result<Vec<GpuCanvasShaderEntry>> {
    let mut cursor = Cursor::new(blob);
    let res = validate_whole_module_container_inner(&mut cursor, target, require_utf8_source);
    cursor.finish(res)
}

fn validate_whole_module_container_inner(
    cursor: &mut Cursor<'_>,
    target: u8,
    require_utf8_source: bool,
) -> CursorResult<Vec<GpuCanvasShaderEntry>> {
    let entry_count = usize::from(cursor.read_u8("shader entry count")?);
    if entry_count == 0 {
        return cursor.fail_str("ShaderAsset whole-module entry table is empty");
    }
    let mut entries = Vec::with_capacity(entry_count);
    for _ in 0..entry_count {
        let stage = decode_stage(cursor, "<slice>", "shader stage", "whole-module")?;
        let logical_entry_point = cursor.read_string("shader logical entry point")?;
        let physical_entry_point = cursor.read_string("shader physical entry point")?;
        if logical_entry_point.is_empty() || physical_entry_point.is_empty() {
            return cursor.fail_fmt(format_args!(
                "ShaderAsset target {target} entry names must not be empty"
            ));
        }
        entries.push(GpuCanvasShaderEntry {
            stage,
            logical_entry_point,
            physical_entry_point,
        });
    }
    let Ok(source_length) = usize::try_from(cursor.read_u32("shader source length")?) else {
        return cursor.fail_str("shader source length is not addressable");
    };
    if source_length == 0 || source_length > MAX_SHADER_MODULE_BYTES {
        return cursor.fail_fmt(format_args!(
            "ShaderAsset target {target} module size must be between 1 and {MAX_SHADER_MODULE_BYTES} bytes"
        ));
    }
    let source_bytes = cursor.read_bytes(source_length, "shader source")?;
    if require_utf8_source && std::str::from_utf8(source_bytes).is_err() {
        return cursor.fail_fmt(format_args!(
            "ShaderAsset target {target} source is not UTF-8"
        ));
    }
    if cursor.remaining() != 0 {
        return cursor.fail_fmt(format_args!(
            "ShaderAsset target {target} source container has trailing bytes"
        ));
    }
    Ok(entries)
}

fn validate_binding_map_payload(target: u8, bytes: &[u8]) -> Result<Vec<GpuCanvasShaderBinding>> {
    let mut cursor = Cursor::new(bytes);
    let res = validate_binding_map_header(&mut cursor, target);
    cursor.finish(res)?;
    decode_binding_map("<slice>", bytes)
}

fn validate_binding_map_header(cursor: &mut Cursor<'_>, target: u8) -> CursorResult<()> {
    if cursor.read_u8("binding-map blob version")? != BINDING_MAP_BLOB_VERSION {
        return cursor.fail_fmt(format_args!(
            "ShaderAsset target {target} has unsupported binding-map blob version"
        ));
    }
    if cursor.read_u8("binding-map allocator version")? != BINDING_MAP_ALLOCATOR_VERSION {
        return cursor.fail_fmt(format_args!(
            "ShaderAsset target {target} has unsupported binding-map allocator version"
        ));
    }
    let entry_size = usize::from(cursor.read_u16("binding-map entry size")?);
    if entry_size < BINDING_MAP_LEGACY_ENTRY_WIRE_SIZE {
        return cursor.fail_fmt(format_args!(
            "ShaderAsset target {target} binding-map entries are too small"
        ));
    }
    let Ok(entry_count) = usize::try_from(cursor.read_u32("binding-map entry count")?) else {
        return cursor.fail_str("binding-map entry count is not addressable");
    };
    let group_size = usize::from(cursor.read_u16("binding-map group size")?);
    let group_count = usize::from(cursor.read_u16("binding-map group count")?);
    if group_count != 0 && group_size < 9 {
        return cursor.fail_str("binding-map group rows are too small");
    }
    let Some(required_bytes) = entry_count
        .checked_mul(entry_size)
        .and_then(|entries| group_count.checked_mul(group_size)?.checked_add(entries))
    else {
        return cursor.fail_str("binding-map byte length overflow");
    };
    if cursor.remaining() != required_bytes {
        return cursor.fail_fmt(format_args!(
            "ShaderAsset target {target} binding map has invalid byte length"
        ));
    }
    Ok(())
}

fn validate_texture_sampler_pairs_section(payload: &[u8]) -> Result<()> {
    let (&count, rest) = payload
        .split_first()
        .ok_or_else(|| asset_err_str("ShaderAsset texture/sampler pair section is empty"))?;
    let expected_bytes = usize::from(count)
        .checked_mul(4)
        .ok_or_else(|| asset_err_str("texture/sampler pair section length overflow"))?;
    if rest.len() != expected_bytes {
        return Err(asset_err_str(
            "ShaderAsset texture/sampler pair section is malformed",
        ));
    }
    Ok(())
}

fn validate_entry_bindings_section(payload: &[u8]) -> Result<()> {
    let mut cursor = Cursor::new(payload);
    let res = validate_entry_bindings_section_inner(&mut cursor);
    cursor.finish(res)
}

fn validate_entry_bindings_section_inner(cursor: &mut Cursor<'_>) -> CursorResult<()> {
    let entry_count = usize::from(cursor.read_u8("entry-bindings count")?);
    if entry_count == 0 {
        return cursor.fail_str("ShaderAsset entry-bindings section is empty");
    }
    for _ in 0..entry_count {
        let _stage = decode_stage(cursor, "<slice>", "entry-bindings stage", "entry-bindings")?;
        let name = cursor.read_string("entry-bindings entry name")?;
        if name.is_empty() {
            return cursor.fail_str("ShaderAsset entry-bindings entry name is empty");
        }
        let binding_count = usize::from(cursor.read_u8("entry-bindings binding count")?);
        let Some(binding_bytes) = binding_count.checked_mul(2) else {
            return cursor.fail_str("entry-bindings binding length overflow");
        };
        let _ = cursor.read_bytes(binding_bytes, "entry-bindings bindings")?;
    }
    if cursor.remaining() != 0 {
        let pair_entry_count = usize::from(cursor.read_u8("entry-bindings pair entry count")?);
        if pair_entry_count != entry_count {
            return cursor.fail_str(
                "ShaderAsset entry-bindings pair table count does not match entry count",
            );
        }
        for _ in 0..entry_count {
            let pair_count = usize::from(cursor.read_u8("entry-bindings pair count")?);
            let Some(pair_bytes) = pair_count.checked_mul(4) else {
                return cursor.fail_str("entry-bindings pair length overflow");
            };
            let _ = cursor.read_bytes(pair_bytes, "entry-bindings pairs")?;
        }
        if cursor.remaining() != 0 {
            return cursor.fail_str("ShaderAsset entry-bindings section has trailing bytes");
        }
    }
    Ok(())
}

/// Slices an unsigned `[0u8]`-enveloped RSTB v4 shader payload (`SignedContentHeader`
/// + RSTB v4) to the variants and sections required by `profile`.
///
/// Fails closed on empty, oversized, signed (`flags & 0x80 != 0`), unsupported-flag,
/// truncated, malformed, or incomplete envelopes.
pub fn slice_enveloped_rstb(enveloped_bytes: &[u8], profile: RstbTargetProfile) -> Result<Vec<u8>> {
    if enveloped_bytes.len() > MAX_RSTB_BYTES {
        return Err(ShaderAssetError::new(format!(
            "ShaderAsset envelope exceeds {MAX_RSTB_BYTES} bytes"
        )));
    }
    let (&flags, rest) = enveloped_bytes
        .split_first()
        .ok_or_else(|| ShaderAssetError::new("signed-content envelope is empty"))?;
    if flags & 0x80 != 0 {
        return Err(ShaderAssetError::new(
            "cannot slice a signed ShaderAsset RSTB envelope",
        ));
    }
    if flags != 0 {
        return Err(ShaderAssetError::new(format!(
            "unsupported unsigned ShaderAsset envelope flags 0x{flags:02x}"
        )));
    }
    let sliced = slice_rstb(rest, profile)?;
    let total = sliced
        .len()
        .checked_add(1)
        .filter(|&n| n <= MAX_RSTB_BYTES)
        .ok_or_else(|| {
            ShaderAssetError::new(format!(
                "sliced ShaderAsset envelope exceeds {MAX_RSTB_BYTES} bytes"
            ))
        })?;
    let mut out = Vec::with_capacity(total);
    out.push(0);
    out.extend_from_slice(&sliced);
    Ok(out)
}

fn encode_canonical_rstb(variants: &[(u8, &[u8])], sections: &[(u8, &[u8])]) -> Result<Vec<u8>> {
    let variant_count = u8::try_from(variants.len())
        .map_err(|_| ShaderAssetError::new("RSTB variant count exceeds u8"))?;
    let section_count = u8::try_from(sections.len())
        .map_err(|_| ShaderAssetError::new("RSTB section count exceeds u8"))?;

    let mut total_size = 8usize
        .checked_add(
            variants
                .len()
                .checked_mul(9)
                .ok_or_else(|| ShaderAssetError::new("RSTB variant table size overflow"))?,
        )
        .ok_or_else(|| ShaderAssetError::new("RSTB container size overflow"))?;
    for (_, payload) in sections {
        let _ = u16::try_from(payload.len())
            .map_err(|_| ShaderAssetError::new("RSTB section payload exceeds u16"))?;
        total_size = total_size
            .checked_add(3)
            .and_then(|n| n.checked_add(payload.len()))
            .ok_or_else(|| ShaderAssetError::new("RSTB container size overflow"))?;
    }
    let mut total_blob_bytes = 0u32;
    for (_, blob) in variants {
        let blob_len = u32::try_from(blob.len())
            .map_err(|_| ShaderAssetError::new("RSTB variant blob exceeds u32"))?;
        total_blob_bytes = total_blob_bytes
            .checked_add(blob_len)
            .ok_or_else(|| ShaderAssetError::new("RSTB blob data exceeds u32"))?;
        total_size = total_size
            .checked_add(blob.len())
            .ok_or_else(|| ShaderAssetError::new("RSTB container size overflow"))?;
    }
    let _ = total_blob_bytes;
    if total_size > MAX_RSTB_BYTES {
        return Err(ShaderAssetError::new(format!(
            "sliced ShaderAsset RSTB exceeds {MAX_RSTB_BYTES} bytes"
        )));
    }

    let mut bytes = Vec::with_capacity(total_size);
    bytes.extend_from_slice(&RSTB_MAGIC.to_le_bytes());
    bytes.extend_from_slice(&RSTB_VERSION.to_le_bytes());
    bytes.push(variant_count);
    bytes.push(section_count);

    let mut running_offset = 0u32;
    for (target, blob) in variants {
        let blob_len = u32::try_from(blob.len())
            .map_err(|_| ShaderAssetError::new("RSTB variant blob exceeds u32"))?;
        bytes.push(*target);
        bytes.extend_from_slice(&running_offset.to_le_bytes());
        bytes.extend_from_slice(&blob_len.to_le_bytes());
        running_offset = running_offset
            .checked_add(blob_len)
            .ok_or_else(|| ShaderAssetError::new("RSTB blob data exceeds u32"))?;
    }
    for (tag, payload) in sections {
        let payload_len = u16::try_from(payload.len())
            .map_err(|_| ShaderAssetError::new("RSTB section payload exceeds u16"))?;
        bytes.push(*tag);
        bytes.extend_from_slice(&payload_len.to_le_bytes());
        bytes.extend_from_slice(payload);
    }
    for (_, blob) in variants {
        bytes.extend_from_slice(blob);
    }
    Ok(bytes)
}

impl GpuCanvasShaderProvenance {
    /// Whether this provenance was minted for exactly `artifact`.
    pub fn authorizes_artifact(&self, artifact: &[u8]) -> bool {
        self.verified_digest(artifact).is_some()
    }

    /// Verifies `artifact` against this provenance in a single SHA-256 pass and
    /// returns the verified 32-byte digest on match.
    pub(crate) fn verified_digest(&self, artifact: &[u8]) -> Option<[u8; 32]> {
        if u64::try_from(artifact.len()).ok() != Some(self.artifact_size) {
            return None;
        }
        let digest: [u8; 32] = Sha256::digest(artifact).into();
        (digest == self.artifact_sha256).then_some(digest)
    }

    /// Mint provenance for `artifact` bytes after an upper layer admitted trusted
    /// exporter output.
    ///
    /// # Safety
    ///
    /// Same safety contract as [`Self::for_verified_artifact_digest_unchecked`].
    #[doc(hidden)]
    pub unsafe fn for_verified_artifact_bytes_unchecked(artifact: &[u8]) -> Option<Self> {
        let size = u64::try_from(artifact.len()).ok()?;
        let digest: [u8; 32] = Sha256::digest(artifact).into();
        // SAFETY: caller upholds `for_verified_artifact_digest_unchecked` invariants.
        Some(unsafe { Self::for_verified_artifact_digest_unchecked(size, digest) })
    }
}

impl GpuCanvasVulkanSpirVShader {
    /// Decodes the Vulkan SPIR-V of the `ShaderAsset` whose exact envelope
    /// bytes are `artifact`: whole-module SPIR-V target 5, its target-13
    /// binding map, the entry-binding bytes and texture/sampler pairs.
    /// `provenance` must authorize these bytes. No source translation occurs.
    pub fn decode(
        name: &str,
        artifact: &[u8],
        provenance: GpuCanvasShaderProvenance,
        shader_asset_id: u32,
    ) -> Result<Self> {
        if !provenance.authorizes_artifact(artifact) {
            return Err(asset_err_fmt(format_args!(
                "ShaderAsset '{name}' Vulkan SPIR-V provenance does not authorize this artifact"
            )));
        }
        let rstb = RstbIndex::parse(artifact)?;
        let source_container = rstb.variant(VULKAN_SPIRV_SOURCE_TARGET).ok_or_else(|| {
            asset_err_fmt(format_args!(
                "ShaderAsset '{name}' has no Vulkan RSTB target-5 SPIR-V source"
            ))
        })?;
        let binding_map = rstb
            .variant(VULKAN_SPIRV_BINDING_MAP_TARGET)
            .ok_or_else(|| {
                asset_err_fmt(format_args!(
                    "ShaderAsset '{name}' has no mandatory Vulkan RSTB target-13 binding map"
                ))
            })?;
        let (code, entries) = decode_whole_module_bytes(name, "SPIR-V", source_container)?;
        Ok(Self {
            code: Arc::from(code),
            entries,
            bindings: decode_binding_map(name, binding_map)?,
            binding_map_bytes: Arc::from(binding_map),
            entry_binding_bytes: Arc::from(rstb.entry_bindings()),
            shader_asset_id,
            texture_sampler_pairs: rstb.texture_sampler_pairs().to_vec(),
            provenance,
        })
    }
}

impl GpuCanvasAppleMetalShader {
    /// Decodes the Apple Metal shader of the `ShaderAsset` whose exact
    /// envelope bytes are `artifact`: whole-module MSL target 2, its
    /// target-10 binding map, and the supplemental reflection that carries
    /// the digests of both and is checked against their decoded tables.
    /// `provenance` must authorize these bytes. No source translation occurs.
    pub fn decode(
        name: &str,
        artifact: &[u8],
        provenance: GpuCanvasShaderProvenance,
        shader_asset_id: u32,
    ) -> Result<Self> {
        if !provenance.authorizes_artifact(artifact) {
            return Err(asset_err_fmt(format_args!(
                "ShaderAsset '{name}' Apple Metal provenance does not authorize this artifact"
            )));
        }
        let rstb = RstbIndex::parse(artifact)?;
        let source_container = rstb.variant(APPLE_METAL_SOURCE_TARGET).ok_or_else(|| {
            asset_err_fmt(format_args!(
                "ShaderAsset '{name}' has no Apple Metal RSTB target-2 MSL source"
            ))
        })?;
        let binding_map = rstb
            .variant(APPLE_METAL_BINDING_MAP_TARGET)
            .ok_or_else(|| {
                asset_err_fmt(format_args!(
                    "ShaderAsset '{name}' has no mandatory Apple Metal RSTB target-10 binding map"
                ))
            })?;
        let reflection = rstb.supplemental_reflection().ok_or_else(|| {
            asset_err_fmt(format_args!(
                "ShaderAsset '{name}' has no supplemental reflection section tag 2"
            ))
        })?;
        let (source, entries) = decode_whole_module_source(name, "MSL", source_container)?;
        let bindings = decode_binding_map(name, binding_map)?;
        let (entry_reflection, binding_reflection) = decode_supplemental_reflection(
            name,
            reflection,
            source_container,
            binding_map,
            &entries,
            &bindings,
        )?;
        Ok(Self {
            source,
            entries,
            bindings,
            binding_map_bytes: Arc::from(binding_map),
            entry_binding_bytes: Arc::from(rstb.entry_bindings()),
            entry_reflection,
            binding_reflection,
            shader_asset_id,
            texture_sampler_pairs: rstb.texture_sampler_pairs().to_vec(),
            provenance,
        })
    }
}

/// Reads an RSTB byte sequence front to back. Every read either returns the
/// bytes it asked for or records an out-of-line error and returns `Err(())`;
/// nothing indexes the input.
struct Cursor<'a> {
    rest: &'a [u8],
    malformed_on_eof: bool,
    err: Option<Box<ShaderAssetError>>,
}

impl<'a> Cursor<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            rest: bytes,
            malformed_on_eof: false,
            err: None,
        }
    }

    fn new_malformed(bytes: &'a [u8]) -> Self {
        Self {
            rest: bytes,
            malformed_on_eof: true,
            err: None,
        }
    }

    fn remaining(&self) -> usize {
        self.rest.len()
    }

    #[cold]
    #[inline(never)]
    fn record_str(&mut self, msg: &str) {
        self.err = Some(Box::new(asset_err_str(msg)));
    }

    #[cold]
    #[inline(never)]
    fn record_fmt(&mut self, args: std::fmt::Arguments<'_>) {
        self.err = Some(Box::new(asset_err_fmt(args)));
    }

    #[cold]
    #[inline(never)]
    fn record_truncated(&mut self, label: &str) {
        if self.malformed_on_eof {
            self.err = Some(Box::new(rstb_malformed()));
        } else {
            self.record_fmt(format_args!("RSTB is truncated in {label}"));
        }
    }

    #[cold]
    #[inline]
    fn fail_str<T>(&mut self, msg: &str) -> CursorResult<T> {
        self.record_str(msg);
        Err(())
    }

    #[cold]
    #[inline]
    fn fail_fmt<T>(&mut self, args: std::fmt::Arguments<'_>) -> CursorResult<T> {
        self.record_fmt(args);
        Err(())
    }

    #[cold]
    #[inline]
    fn fail_malformed<T>(&mut self) -> CursorResult<T> {
        self.err = Some(Box::new(rstb_malformed()));
        Err(())
    }

    #[cold]
    #[inline(never)]
    fn take_err(&mut self) -> ShaderAssetError {
        self.err.take().map_or_else(rstb_malformed, |e| *e)
    }

    #[inline]
    fn finish<T>(&mut self, res: CursorResult<T>) -> Result<T> {
        match res {
            Ok(v) => Ok(v),
            Err(()) => Err(self.take_err()),
        }
    }

    #[inline(never)]
    fn read_bytes(&mut self, length: usize, label: &str) -> CursorResult<&'a [u8]> {
        let Some((value, rest)) = self.rest.split_at_checked(length) else {
            self.record_truncated(label);
            return Err(());
        };
        self.rest = rest;
        Ok(value)
    }

    #[inline(never)]
    fn read_digest(&mut self, label: &str) -> CursorResult<[u8; 32]> {
        let bytes = self.read_bytes(32, label)?;
        bytes.try_into().map_err(|_| self.record_truncated(label))
    }

    #[inline(never)]
    fn read_u8(&mut self, label: &str) -> CursorResult<u8> {
        let Some((&value, rest)) = self.rest.split_first() else {
            self.record_truncated(label);
            return Err(());
        };
        self.rest = rest;
        Ok(value)
    }

    #[inline(never)]
    fn read_u16(&mut self, label: &str) -> CursorResult<u16> {
        let bytes = self.read_bytes(2, label)?;
        Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    #[inline(never)]
    fn read_u32(&mut self, label: &str) -> CursorResult<u32> {
        let bytes = self.read_bytes(4, label)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    #[inline(never)]
    fn read_u64(&mut self, label: &str) -> CursorResult<u64> {
        let bytes = self.read_bytes(8, label)?;
        Ok(u64::from_le_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]))
    }

    #[inline(never)]
    fn read_string(&mut self, label: &str) -> CursorResult<String> {
        let length = usize::from(self.read_u16(label)?);
        let bytes = self.read_bytes(length, label)?;
        match std::str::from_utf8(bytes) {
            Ok(s) => Ok(s.to_owned()),
            Err(_) => self.fail_fmt(format_args!("RSTB {label} is not UTF-8")),
        }
    }
}

pub fn decode_whole_module_wgsl(
    name: &str,
    source_container: &[u8],
    binding_map: &[u8],
    shader_asset_id: u32,
    texture_sampler_pairs: Vec<GpuCanvasShaderTextureSamplerPair>,
    entry_binding_bytes: std::sync::Arc<[u8]>,
) -> Result<GpuCanvasShader> {
    let (source, entries) = decode_whole_module_source(name, "WGSL", source_container)?;
    Ok(GpuCanvasShader {
        source,
        entries,
        bindings: decode_binding_map(name, binding_map)?,
        binding_map_bytes: Arc::from(binding_map),
        entry_binding_bytes,
        shader_asset_id,
        texture_sampler_pairs,
    })
}

pub fn decode_per_entry_glsl(
    name: &str,
    source_container: &[u8],
) -> Result<(Vec<GpuCanvasShaderEntry>, Vec<String>)> {
    let mut cursor = Cursor::new(source_container);
    let res = decode_per_entry_glsl_inner(&mut cursor, name);
    cursor.finish(res)
}

fn decode_per_entry_glsl_inner(
    cursor: &mut Cursor<'_>,
    name: &str,
) -> CursorResult<(Vec<GpuCanvasShaderEntry>, Vec<String>)> {
    let entry_count = usize::from(cursor.read_u8("GLSL entry count")?);
    if entry_count == 0 {
        return cursor.fail_fmt(format_args!(
            "ShaderAsset '{name}' GLSL entry table is empty"
        ));
    }
    let mut entries = Vec::with_capacity(entry_count);
    let mut sources = Vec::with_capacity(entry_count);
    for _ in 0..entry_count {
        let stage = decode_stage(cursor, name, "GLSL shader stage", "WebGL2")?;
        let logical_entry_point = cursor.read_string("GLSL logical entry point")?;
        let physical_entry_point = cursor.read_string("GLSL physical entry point")?;
        let Ok(source_length) = usize::try_from(cursor.read_u32("GLSL source length")?) else {
            return cursor.fail_str("GLSL source length is not addressable");
        };
        let source_bytes = cursor.read_bytes(source_length, "GLSL source")?;
        // visitShaderAssetModules parses the whole per-entry container, but
        // only vertex/fragment entries create GLSL modules.
        if stage == GpuCanvasShaderStage::Compute {
            continue;
        }
        if logical_entry_point.is_empty() || physical_entry_point != "main" {
            return cursor.fail_fmt(format_args!(
                "ShaderAsset '{name}' WebGL2 entries require a logical name and physical entry 'main'"
            ));
        }
        if source_length == 0 || source_length > MAX_SHADER_MODULE_BYTES {
            return cursor.fail_fmt(format_args!(
                "ShaderAsset '{name}' GLSL module size must be between 1 and {MAX_SHADER_MODULE_BYTES} bytes"
            ));
        }
        let Ok(source_str) = std::str::from_utf8(source_bytes) else {
            return cursor.fail_fmt(format_args!(
                "ShaderAsset '{name}' GLSL source is not UTF-8"
            ));
        };
        let source = source_str.to_owned();
        if !source.starts_with("#version 300 es") {
            return cursor.fail_fmt(format_args!(
                "ShaderAsset '{name}' WebGL2 source is not GLSL ES 3.00"
            ));
        }
        entries.push(GpuCanvasShaderEntry {
            stage,
            logical_entry_point,
            physical_entry_point,
        });
        sources.push(source);
    }
    if cursor.remaining() != 0 {
        return cursor.fail_fmt(format_args!(
            "ShaderAsset '{name}' GLSL entry container has trailing bytes"
        ));
    }
    Ok((entries, sources))
}

pub fn validate_gl_fixup(name: &str, stage: &str, bytes: &[u8]) -> Result<()> {
    let mut cursor = Cursor::new(bytes);
    let res = validate_gl_fixup_inner(&mut cursor, name, stage);
    cursor.finish(res)
}

fn validate_gl_fixup_inner(cursor: &mut Cursor<'_>, name: &str, stage: &str) -> CursorResult<()> {
    if cursor.read_u8("GL fixup version")? != 1 {
        return cursor.fail_fmt(format_args!(
            "ShaderAsset '{name}' {stage} GL fixup has unsupported version"
        ));
    }
    let count = usize::from(cursor.read_u16("GL fixup count")?);
    for _ in 0..count {
        let kind = cursor.read_u8("GL fixup kind")?;
        if kind > 1 {
            return cursor.fail_fmt(format_args!(
                "ShaderAsset '{name}' {stage} GL fixup has unknown kind {kind}"
            ));
        }
        let _slot = cursor.read_u8("GL fixup slot")?;
        let entry_name = cursor.read_string("GL fixup name")?;
        if entry_name.is_empty() {
            return cursor.fail_fmt(format_args!(
                "ShaderAsset '{name}' {stage} GL fixup has an empty name"
            ));
        }
    }
    if cursor.remaining() != 0 {
        return cursor.fail_fmt(format_args!(
            "ShaderAsset '{name}' {stage} GL fixup has trailing bytes"
        ));
    }
    Ok(())
}

#[inline(never)]
fn decode_whole_module_header<'a>(
    cursor: &mut Cursor<'a>,
    name: &str,
    language: &str,
) -> CursorResult<(Vec<GpuCanvasShaderEntry>, usize)> {
    let entry_count = usize::from(cursor.read_u8("shader entry count")?);
    if entry_count == 0 {
        return cursor.fail_fmt(format_args!(
            "ShaderAsset '{name}' {language} entry table is empty"
        ));
    }
    let mut entries = Vec::with_capacity(entry_count);
    for _ in 0..entry_count {
        let stage = decode_stage(cursor, name, "shader stage", language)?;
        entries.push(GpuCanvasShaderEntry {
            stage,
            logical_entry_point: cursor.read_string("shader logical entry point")?,
            physical_entry_point: cursor.read_string("shader physical entry point")?,
        });
    }

    let Ok(source_length) = usize::try_from(cursor.read_u32("shader source length")?) else {
        return cursor.fail_str("shader source length is not addressable");
    };
    Ok((entries, source_length))
}

fn decode_whole_module_source(
    name: &str,
    language: &str,
    source_container: &[u8],
) -> Result<(String, Vec<GpuCanvasShaderEntry>)> {
    let mut cursor = Cursor::new(source_container);
    let res = (|| {
        let (entries, source_length) = decode_whole_module_header(&mut cursor, name, language)?;
        if source_length == 0 || source_length > MAX_SHADER_MODULE_BYTES {
            return cursor.fail_fmt(format_args!(
                "ShaderAsset '{name}' {language} module size must be between 1 and {MAX_SHADER_MODULE_BYTES} bytes"
            ));
        }
        let raw = cursor.read_bytes(source_length, "shader source")?;
        let Ok(source_str) = std::str::from_utf8(raw) else {
            return cursor.fail_fmt(format_args!(
                "ShaderAsset '{name}' {language} source is not UTF-8"
            ));
        };
        Ok((source_str.to_owned(), entries))
    })();
    cursor.finish(res)
}

fn decode_whole_module_bytes(
    name: &str,
    language: &str,
    source_container: &[u8],
) -> Result<(Vec<u8>, Vec<GpuCanvasShaderEntry>)> {
    let mut cursor = Cursor::new(source_container);
    let res = (|| {
        let (entries, source_length) = decode_whole_module_header(&mut cursor, name, language)?;
        let source = cursor.read_bytes(source_length, "shader source")?.to_vec();
        Ok((source, entries))
    })();
    cursor.finish(res)
}

pub fn decode_binding_map(name: &str, bytes: &[u8]) -> Result<Vec<GpuCanvasShaderBinding>> {
    let mut cursor = Cursor::new(bytes);
    let res = decode_binding_map_inner(&mut cursor, name);
    cursor.finish(res)
}

fn decode_binding_map_inner(
    cursor: &mut Cursor<'_>,
    name: &str,
) -> CursorResult<Vec<GpuCanvasShaderBinding>> {
    if cursor.read_u8("binding-map blob version")? != BINDING_MAP_BLOB_VERSION {
        return cursor.fail_fmt(format_args!(
            "ShaderAsset '{name}' has unsupported WGSL binding-map blob version"
        ));
    }
    if cursor.read_u8("binding-map allocator version")? != BINDING_MAP_ALLOCATOR_VERSION {
        return cursor.fail_fmt(format_args!(
            "ShaderAsset '{name}' has unsupported WGSL binding-map allocator version"
        ));
    }
    let entry_size = usize::from(cursor.read_u16("binding-map entry size")?);
    if entry_size < BINDING_MAP_LEGACY_ENTRY_WIRE_SIZE {
        return cursor.fail_fmt(format_args!(
            "ShaderAsset '{name}' WGSL binding-map entries are too small"
        ));
    }
    let Ok(entry_count) = usize::try_from(cursor.read_u32("binding-map entry count")?) else {
        return cursor.fail_str("binding-map entry count is not addressable");
    };
    let group_size = usize::from(cursor.read_u16("binding-map group size")?);
    let group_count = usize::from(cursor.read_u16("binding-map group count")?);
    if group_count != 0 && group_size < 9 {
        return cursor.fail_str("binding-map group rows are too small");
    }
    let Some(required_bytes) = entry_count
        .checked_mul(entry_size)
        .and_then(|entries| group_count.checked_mul(group_size)?.checked_add(entries))
    else {
        return cursor.fail_str("binding-map byte length overflow");
    };
    if cursor.remaining() < required_bytes {
        return cursor.fail_fmt(format_args!(
            "ShaderAsset '{name}' WGSL binding map is truncated"
        ));
    }

    let mut bindings = Vec::with_capacity(entry_count);
    let slot = |raw: u16| (raw != BINDING_MAP_ABSENT).then_some(raw);
    for _ in 0..entry_count {
        // A row is at least the legacy 14 bytes (checked above); bytes past the
        // fields this reader knows are append-only extensions and are skipped.
        let row_bytes = cursor.read_bytes(entry_size, "binding-map entry")?;
        let saved_rest = cursor.rest;
        cursor.rest = row_bytes;
        let group = cursor.read_u8("binding-map entry")?;
        let binding = cursor.read_u8("binding-map entry")?;
        let kind_raw = cursor.read_u8("binding-map entry")?;
        let kind = decode_resource_kind(cursor, name, kind_raw)?;
        let stage_mask = cursor.read_u8("binding-map entry")?;
        let backend_space = cursor.read_u8("binding-map entry")?;
        let backend_slots = [
            slot(cursor.read_u16("binding-map entry")?),
            slot(cursor.read_u16("binding-map entry")?),
            slot(cursor.read_u16("binding-map entry")?),
        ];
        let view_dim_raw = cursor.read_u8("binding-map entry")?;
        let texture_view_dimension = decode_texture_view_dimension(cursor, name, view_dim_raw)?;
        let sample_type_raw = cursor.read_u8("binding-map entry")?;
        let texture_sample_type = decode_texture_sample_type(cursor, name, sample_type_raw)?;
        let texture_multisampled = cursor.read_u8("binding-map entry")? != 0;
        let min_binding_size = if entry_size >= BINDING_MAP_ENTRY_WIRE_SIZE {
            cursor.read_u32("binding-map entry")?
        } else {
            0
        };
        cursor.rest = saved_rest;
        bindings.push(GpuCanvasShaderBinding {
            group,
            binding,
            kind,
            stage_mask,
            backend_space,
            backend_slots,
            texture_view_dimension,
            texture_sample_type,
            texture_multisampled,
            min_binding_size,
        });
    }
    Ok(bindings)
}

fn decode_supplemental_reflection(
    name: &str,
    bytes: &[u8],
    source_container: &[u8],
    binding_map: &[u8],
    entries: &[GpuCanvasShaderEntry],
    bindings: &[GpuCanvasShaderBinding],
) -> Result<(
    Vec<GpuCanvasShaderEntryReflection>,
    Vec<GpuCanvasShaderBindingReflection>,
)> {
    let mut cursor = Cursor::new(bytes);
    let res = decode_supplemental_reflection_inner(
        &mut cursor,
        name,
        source_container,
        binding_map,
        entries,
        bindings,
    );
    cursor.finish(res)
}

fn decode_supplemental_reflection_inner(
    cursor: &mut Cursor<'_>,
    name: &str,
    source_container: &[u8],
    binding_map: &[u8],
    entries: &[GpuCanvasShaderEntry],
    bindings: &[GpuCanvasShaderBinding],
) -> CursorResult<(
    Vec<GpuCanvasShaderEntryReflection>,
    Vec<GpuCanvasShaderBindingReflection>,
)> {
    if cursor.read_u8("reflection version")? != SUPPLEMENTAL_REFLECTION_VERSION {
        return cursor.fail_fmt(format_args!(
            "ShaderAsset '{name}' has unsupported supplemental reflection version"
        ));
    }
    let expected_source = cursor.read_digest("reflection source digest")?;
    let expected_map = cursor.read_digest("reflection binding-map digest")?;
    if expected_source != <[u8; 32]>::from(Sha256::digest(source_container))
        || expected_map != <[u8; 32]>::from(Sha256::digest(binding_map))
    {
        return cursor.fail_fmt(format_args!(
            "ShaderAsset '{name}' supplemental reflection does not match target 2/10 bytes"
        ));
    }

    let entry_count = usize::from(cursor.read_u8("reflection entry count")?);
    if entry_count != entries.len() {
        return cursor.fail_fmt(format_args!(
            "ShaderAsset '{name}' supplemental reflection entry count does not match MSL"
        ));
    }
    let mut entry_reflection = Vec::with_capacity(entry_count);
    for expected in entries {
        let stage = decode_stage(cursor, name, "reflection entry stage", "reflection")?;
        let logical_entry_point = cursor.read_string("reflection logical entry point")?;
        let physical_entry_point = cursor.read_string("reflection physical entry point")?;
        if stage != expected.stage
            || logical_entry_point != expected.logical_entry_point
            || physical_entry_point != expected.physical_entry_point
        {
            return cursor.fail_fmt(format_args!(
                "ShaderAsset '{name}' supplemental reflection entry does not match MSL entry table"
            ));
        }
        let workgroup_size = [
            cursor.read_u32("reflection workgroup x")?,
            cursor.read_u32("reflection workgroup y")?,
            cursor.read_u32("reflection workgroup z")?,
        ];
        if workgroup_size.contains(&0)
            || (stage != GpuCanvasShaderStage::Compute && workgroup_size != [1, 1, 1])
        {
            return cursor.fail_fmt(format_args!(
                "ShaderAsset '{name}' has invalid reflected workgroup size"
            ));
        }
        let input_count = usize::from(cursor.read_u8("reflection input count")?);
        let output_count = usize::from(cursor.read_u8("reflection output count")?);
        let inputs = decode_interface_variables(name, cursor, input_count)?;
        let outputs = decode_interface_variables(name, cursor, output_count)?;
        entry_reflection.push(GpuCanvasShaderEntryReflection {
            stage,
            logical_entry_point,
            physical_entry_point,
            workgroup_size,
            inputs,
            outputs,
        });
    }

    let binding_count = usize::from(cursor.read_u16("reflection binding count")?);
    if binding_count != bindings.len() {
        return cursor.fail_fmt(format_args!(
            "ShaderAsset '{name}' supplemental reflection binding count does not match target 10"
        ));
    }
    let mut binding_reflection = Vec::with_capacity(binding_count);
    for expected in bindings {
        let group = cursor.read_u8("reflection binding group")?;
        let binding = cursor.read_u8("reflection binding index")?;
        let array_count = cursor.read_u16("reflection binding array count")?;
        let min_buffer_size = cursor.read_u64("reflection minimum buffer size")?;
        if (group, binding) != (expected.group, expected.binding) || array_count == 0 {
            return cursor.fail_fmt(format_args!(
                "ShaderAsset '{name}' supplemental reflection binding does not match target 10"
            ));
        }
        let is_buffer = matches!(
            expected.kind,
            GpuCanvasShaderResourceKind::UniformBuffer
                | GpuCanvasShaderResourceKind::StorageBufferReadOnly
                | GpuCanvasShaderResourceKind::StorageBufferReadWrite
        );
        if is_buffer == (min_buffer_size == 0) {
            return cursor.fail_fmt(format_args!(
                "ShaderAsset '{name}' supplemental reflection has invalid minimum buffer size"
            ));
        }
        binding_reflection.push(GpuCanvasShaderBindingReflection {
            group,
            binding,
            array_count,
            min_buffer_size,
        });
    }
    if cursor.remaining() != 0 {
        return cursor.fail_fmt(format_args!(
            "ShaderAsset '{name}' supplemental reflection has trailing bytes"
        ));
    }
    Ok((entry_reflection, binding_reflection))
}

fn decode_interface_variables(
    name: &str,
    cursor: &mut Cursor<'_>,
    count: usize,
) -> CursorResult<Vec<GpuCanvasShaderInterfaceVariable>> {
    let mut result = Vec::with_capacity(count);
    for _ in 0..count {
        let binding_kind = cursor.read_u8("interface binding kind")?;
        let value = cursor.read_u16("interface binding value")?;
        let type_raw = cursor.read_u8("interface type")?;
        let interface_type = decode_interface_type(cursor, name, type_raw)?;
        let interpolation = cursor.read_u8("interface interpolation")?;
        let sampling = cursor.read_u8("interface sampling")?;
        let binding = match binding_kind {
            0 => GpuCanvasShaderInterfaceBinding::Location {
                location: value,
                interpolation: decode_optional_interpolation(cursor, name, interpolation)?,
                sampling: decode_optional_sampling(cursor, name, sampling)?,
            },
            1 if interpolation == u8::MAX && sampling == u8::MAX => {
                GpuCanvasShaderInterfaceBinding::Builtin(decode_builtin(cursor, name, value)?)
            }
            _ => {
                return cursor.fail_fmt(format_args!(
                    "ShaderAsset '{name}' has invalid reflected interface binding"
                ));
            }
        };
        if result
            .iter()
            .any(|variable: &GpuCanvasShaderInterfaceVariable| variable.binding == binding)
        {
            return cursor.fail_fmt(format_args!(
                "ShaderAsset '{name}' has duplicate reflected interface binding"
            ));
        }
        result.push(GpuCanvasShaderInterfaceVariable {
            binding,
            interface_type,
        });
    }
    Ok(result)
}

#[inline(never)]
fn decode_stage(
    cursor: &mut Cursor<'_>,
    name: &str,
    read_label: &str,
    label: &str,
) -> CursorResult<GpuCanvasShaderStage> {
    match cursor.read_u8(read_label)? {
        0 => Ok(GpuCanvasShaderStage::Vertex),
        1 => Ok(GpuCanvasShaderStage::Fragment),
        2 => Ok(GpuCanvasShaderStage::Compute),
        other => cursor.fail_fmt(format_args!(
            "ShaderAsset '{name}' {label} stage {other} is unsupported"
        )),
    }
}

fn decode_interface_type(
    cursor: &mut Cursor<'_>,
    name: &str,
    value: u8,
) -> CursorResult<GpuCanvasShaderInterfaceType> {
    use GpuCanvasShaderInterfaceType::*;
    match [
        Float, Float2, Float3, Float4, Sint, Sint2, Sint3, Sint4, Uint, Uint2, Uint3, Uint4, Bool,
    ]
    .get(usize::from(value))
    .copied()
    {
        Some(v) => Ok(v),
        None => cursor.fail_fmt(format_args!(
            "ShaderAsset '{name}' has invalid reflected interface type"
        )),
    }
}

fn decode_optional_interpolation(
    cursor: &mut Cursor<'_>,
    name: &str,
    value: u8,
) -> CursorResult<Option<GpuCanvasShaderInterpolation>> {
    use GpuCanvasShaderInterpolation::*;
    if value == u8::MAX {
        return Ok(None);
    }
    match [Perspective, Linear, Flat].get(usize::from(value)).copied() {
        Some(v) => Ok(Some(v)),
        None => cursor.fail_fmt(format_args!(
            "ShaderAsset '{name}' has invalid reflected interpolation"
        )),
    }
}

fn decode_optional_sampling(
    cursor: &mut Cursor<'_>,
    name: &str,
    value: u8,
) -> CursorResult<Option<GpuCanvasShaderSampling>> {
    use GpuCanvasShaderSampling::*;
    if value == u8::MAX {
        return Ok(None);
    }
    match [Center, Centroid, Sample, First, Either]
        .get(usize::from(value))
        .copied()
    {
        Some(v) => Ok(Some(v)),
        None => cursor.fail_fmt(format_args!(
            "ShaderAsset '{name}' has invalid reflected sampling"
        )),
    }
}

fn decode_builtin(
    cursor: &mut Cursor<'_>,
    name: &str,
    value: u16,
) -> CursorResult<GpuCanvasShaderBuiltin> {
    use GpuCanvasShaderBuiltin::*;
    match [
        VertexIndex,
        InstanceIndex,
        Position,
        FrontFacing,
        FragDepth,
        SampleIndex,
        SampleMask,
    ]
    .get(usize::from(value))
    .copied()
    {
        Some(v) => Ok(v),
        None => cursor.fail_fmt(format_args!(
            "ShaderAsset '{name}' has invalid reflected builtin"
        )),
    }
}

fn decode_resource_kind(
    cursor: &mut Cursor<'_>,
    name: &str,
    value: u8,
) -> CursorResult<GpuCanvasShaderResourceKind> {
    match value {
        0 => Ok(GpuCanvasShaderResourceKind::UniformBuffer),
        1 => Ok(GpuCanvasShaderResourceKind::StorageBufferReadOnly),
        2 => Ok(GpuCanvasShaderResourceKind::StorageBufferReadWrite),
        3 => Ok(GpuCanvasShaderResourceKind::SampledTexture),
        4 => Ok(GpuCanvasShaderResourceKind::StorageTexture),
        5 => Ok(GpuCanvasShaderResourceKind::Sampler),
        6 => Ok(GpuCanvasShaderResourceKind::ComparisonSampler),
        other => cursor.fail_fmt(format_args!(
            "ShaderAsset '{name}' WGSL binding map has unknown resource kind {other}"
        )),
    }
}

fn decode_texture_view_dimension(
    cursor: &mut Cursor<'_>,
    name: &str,
    value: u8,
) -> CursorResult<GpuCanvasShaderTextureViewDimension> {
    match value {
        0 => Ok(GpuCanvasShaderTextureViewDimension::Undefined),
        1 => Ok(GpuCanvasShaderTextureViewDimension::D1),
        2 => Ok(GpuCanvasShaderTextureViewDimension::D2),
        3 => Ok(GpuCanvasShaderTextureViewDimension::D2Array),
        4 => Ok(GpuCanvasShaderTextureViewDimension::Cube),
        5 => Ok(GpuCanvasShaderTextureViewDimension::CubeArray),
        6 => Ok(GpuCanvasShaderTextureViewDimension::D3),
        other => cursor.fail_fmt(format_args!(
            "ShaderAsset '{name}' WGSL binding map has unknown texture view dimension {other}"
        )),
    }
}

fn decode_texture_sample_type(
    cursor: &mut Cursor<'_>,
    name: &str,
    value: u8,
) -> CursorResult<GpuCanvasShaderTextureSampleType> {
    match value {
        0 => Ok(GpuCanvasShaderTextureSampleType::Undefined),
        1 => Ok(GpuCanvasShaderTextureSampleType::Float),
        2 => Ok(GpuCanvasShaderTextureSampleType::UnfilterableFloat),
        3 => Ok(GpuCanvasShaderTextureSampleType::Depth),
        4 => Ok(GpuCanvasShaderTextureSampleType::Sint),
        5 => Ok(GpuCanvasShaderTextureSampleType::Uint),
        other => cursor.fail_fmt(format_args!(
            "ShaderAsset '{name}' WGSL binding map has unknown texture sample type {other}"
        )),
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]
mod tests {
    use super::*;
    use crate::nxif::{
        Material3dFlags, ShaderGeometryKind, ShaderHookKind, ShaderInterface, ShaderReadFlags,
        encode_shader_interface,
    };
    use crate::shader_hook_runner::decode_hook_artifact;
    use crate::{GpuCanvasShaderArtifact, GpuCanvasShaderProfile};

    fn whole_module_container(entries: &[(u8, &str, &str)], source: &[u8]) -> Vec<u8> {
        let mut out = vec![entries.len() as u8];
        for &(stage, logical, physical) in entries {
            out.push(stage);
            out.extend_from_slice(&(logical.len() as u16).to_le_bytes());
            out.extend_from_slice(logical.as_bytes());
            out.extend_from_slice(&(physical.len() as u16).to_le_bytes());
            out.extend_from_slice(physical.as_bytes());
        }
        out.extend_from_slice(&(source.len() as u32).to_le_bytes());
        out.extend_from_slice(source);
        out
    }

    fn per_entry_glsl_container(entries: &[(u8, &str, &str, &[u8])]) -> Vec<u8> {
        let mut out = vec![entries.len() as u8];
        for &(stage, logical, physical, source) in entries {
            out.push(stage);
            out.extend_from_slice(&(logical.len() as u16).to_le_bytes());
            out.extend_from_slice(logical.as_bytes());
            out.extend_from_slice(&(physical.len() as u16).to_le_bytes());
            out.extend_from_slice(physical.as_bytes());
            out.extend_from_slice(&(source.len() as u32).to_le_bytes());
            out.extend_from_slice(source);
        }
        out
    }

    fn empty_binding_map_v3() -> Vec<u8> {
        let mut out = Vec::new();
        out.push(BINDING_MAP_BLOB_VERSION);
        out.push(BINDING_MAP_ALLOCATOR_VERSION);
        out.extend_from_slice(&(BINDING_MAP_ENTRY_WIRE_SIZE as u16).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // entry_count = 0
        out.extend_from_slice(&9u16.to_le_bytes()); // group_size = 9
        out.extend_from_slice(&0u16.to_le_bytes()); // group_count = 0
        out
    }

    fn empty_gl_fixup() -> Vec<u8> {
        vec![1, 0, 0]
    }

    fn build_metal_reflection(source_container: &[u8], binding_map: &[u8]) -> Vec<u8> {
        let mut out = vec![SUPPLEMENTAL_REFLECTION_VERSION];
        out.extend_from_slice(&Sha256::digest(source_container));
        out.extend_from_slice(&Sha256::digest(binding_map));
        out.push(2); // 2 entries: vs_main, fs_main
        for (stage, name) in [(0u8, "vs_main"), (1u8, "fs_main")] {
            out.push(stage);
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            for wg in [1u32, 1, 1] {
                out.extend_from_slice(&wg.to_le_bytes());
            }
            out.push(0); // inputs
            out.push(0); // outputs
        }
        out.extend_from_slice(&0u16.to_le_bytes()); // 0 bindings
        out
    }

    fn sample_interface() -> ShaderInterface {
        ShaderInterface {
            hook_kind: ShaderHookKind::Surface,
            geometry: ShaderGeometryKind::Quad,
            reads: ShaderReadFlags {
                uses_time: true,
                ..ShaderReadFlags::default()
            },
            ubo_size: 0,
            fields: Vec::new(),
            textures: Vec::new(),
            passes: Vec::new(),
            material_flags: Material3dFlags::default(),
        }
    }

    fn valid_entry_bindings() -> Vec<u8> {
        let mut out = vec![2u8]; // 2 entries: vs_main, fs_main
        for (stage, name) in [(0u8, "vs_main"), (1u8, "fs_main")] {
            out.push(stage);
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.push(0); // 0 bindings
        }
        out
    }

    fn synthetic_enveloped_all_targets() -> Vec<u8> {
        let entries = [(0u8, "vs_main", "vs_main"), (1u8, "fs_main", "fs_main")];
        let wgsl_src = whole_module_container(
            &entries,
            b"@vertex fn vs_main() -> @builtin(position) vec4<f32> { return vec4<f32>(0.0); }\n@fragment fn fs_main() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }\n",
        );
        let glsl_src = per_entry_glsl_container(&[
            (0, "vs_main", "main", b"#version 300 es\nvoid main() { gl_Position = vec4(0.0); }\n"),
            (
                1,
                "fs_main",
                "main",
                b"#version 300 es\nprecision highp float;\nout vec4 o; void main() { o = vec4(1.0); }\n",
            ),
        ]);
        let metal_src = whole_module_container(
            &entries,
            b"#include <metal_stdlib>\nusing namespace metal;\nvertex float4 vs_main() { return float4(0.0); }\nfragment float4 fs_main() { return float4(1.0); }\n",
        );
        // SPIR-V magic word + minimal header bytes for decode_whole_module_bytes.
        let spirv_src = whole_module_container(&entries, &[0x03, 0x02, 0x23, 0x07, 0, 0, 1, 0]);
        let bmap = empty_binding_map_v3();
        let fixup = empty_gl_fixup();
        let metal_reflection = build_metal_reflection(&metal_src, &bmap);
        let nxif = encode_shader_interface(&sample_interface()).unwrap();
        let pairs = vec![1u8, 0, 1, 0, 2]; // 1 texture/sampler pair
        let entry_bindings = valid_entry_bindings();

        let variants: Vec<(u8, &[u8])> = vec![
            (WGSL_SOURCE_TARGET, &wgsl_src),
            (WGSL_BINDING_MAP_TARGET, &bmap),
            (WEBGL2_SOURCE_TARGET, &glsl_src),
            (WEBGL2_BINDING_MAP_TARGET, &bmap),
            (WEBGL2_VERTEX_FIXUP_TARGET, &fixup),
            (WEBGL2_FRAGMENT_FIXUP_TARGET, &fixup),
            (APPLE_METAL_SOURCE_TARGET, &metal_src),
            (APPLE_METAL_BINDING_MAP_TARGET, &bmap),
            (VULKAN_SPIRV_SOURCE_TARGET, &spirv_src),
            (VULKAN_SPIRV_BINDING_MAP_TARGET, &bmap),
        ];
        let sections: Vec<(u8, &[u8])> = vec![
            (TEXTURE_SAMPLER_PAIR_SECTION, &pairs),
            (ENTRY_BINDINGS_SECTION, &entry_bindings),
            (SUPPLEMENTAL_REFLECTION_SECTION, &metal_reflection),
            (NUX_INTERFACE_SECTION, &nxif),
        ];
        let rstb = encode_canonical_rstb(&variants, &sections).unwrap();
        let mut enveloped = Vec::with_capacity(1 + rstb.len());
        enveloped.push(0);
        enveloped.extend_from_slice(&rstb);
        enveloped
    }

    #[test]
    fn profile_name_round_trip_and_manifest_targets() {
        for (name, profile, expected_targets) in [
            (
                "all",
                RstbTargetProfile::All,
                &["wgsl", "glsl", "metal", "spirv"][..],
            ),
            ("apple", RstbTargetProfile::AppleMetal, &["metal"][..]),
            ("android", RstbTargetProfile::AndroidVulkan, &["spirv"][..]),
            ("web", RstbTargetProfile::Web, &["wgsl", "glsl"][..]),
        ] {
            assert_eq!(RstbTargetProfile::parse_name(name), Some(profile));
            assert_eq!(name.parse::<RstbTargetProfile>().unwrap(), profile);
            assert_eq!(profile.as_str(), name);
            assert_eq!(profile.to_string(), name);
            assert_eq!(profile.manifest_shader_targets(), expected_targets);
        }
        assert!(RstbTargetProfile::All.includes_native_targets());
        assert!(RstbTargetProfile::AppleMetal.includes_native_targets());
        assert!(RstbTargetProfile::AndroidVulkan.includes_native_targets());
        assert!(!RstbTargetProfile::Web.includes_native_targets());
        assert_eq!(RstbTargetProfile::parse_name("ios"), None);
        assert!("metal".parse::<RstbTargetProfile>().is_err());
    }

    #[test]
    fn slice_enveloped_rstb_preserves_platform_decoders_nxif_and_provenance() {
        let full = synthetic_enveloped_all_targets();
        let full_provenance =
            unsafe { GpuCanvasShaderProvenance::for_verified_artifact_bytes_unchecked(&full) }
                .unwrap();

        // All is a canonical byte-for-byte identity.
        let all = slice_enveloped_rstb(&full, RstbTargetProfile::All).unwrap();
        assert_eq!(all, full);

        // AppleMetal: keeps Metal MSL + Metal binding map + section 128 + pairs + entry bindings + NXIF.
        let apple = slice_enveloped_rstb(&full, RstbTargetProfile::AppleMetal).unwrap();
        assert!(apple.len() < full.len());
        let apple_idx = RstbIndex::parse(&apple).unwrap();
        assert!(apple_idx.variant(APPLE_METAL_SOURCE_TARGET).is_some());
        assert!(apple_idx.variant(APPLE_METAL_BINDING_MAP_TARGET).is_some());
        assert!(apple_idx.supplemental_reflection().is_some());
        assert!(apple_idx.variant(WGSL_SOURCE_TARGET).is_none());
        assert!(apple_idx.variant(WEBGL2_SOURCE_TARGET).is_none());
        assert!(apple_idx.variant(VULKAN_SPIRV_SOURCE_TARGET).is_none());
        assert_eq!(apple_idx.texture_sampler_pairs().len(), 1);
        assert!(!apple_idx.entry_bindings().is_empty());
        assert_eq!(
            apple_idx.decode_nux_interface().unwrap(),
            Some(sample_interface())
        );

        // Provenance must authorize the EXACT sliced bytes, never the unsliced bytes or None.
        let apple_prov =
            unsafe { GpuCanvasShaderProvenance::for_verified_artifact_bytes_unchecked(&apple) }
                .unwrap();
        assert!(
            GpuCanvasAppleMetalShader::decode("fx", &apple, full_provenance.clone(), 1).is_err(),
            "unsliced provenance must not authorize sliced Metal bytes"
        );
        assert!(
            decode_hook_artifact(1, &apple, None, GpuCanvasShaderProfile::TrustedAppleMetal)
                .is_err(),
            "missing provenance must fail closed on sliced Metal bytes"
        );
        let decoded_metal = decode_hook_artifact(
            1,
            &apple,
            Some(apple_prov),
            GpuCanvasShaderProfile::TrustedAppleMetal,
        )
        .expect("AppleMetal slice decodes under matching provenance");
        assert!(matches!(
            decoded_metal,
            GpuCanvasShaderArtifact::TrustedAppleMetal(_)
        ));
        assert!(decode_hook_artifact(1, &apple, None, GpuCanvasShaderProfile::WebGpu).is_err());

        // AndroidVulkan: keeps SPIR-V + Vulkan binding map + pairs + entry bindings + NXIF, drops section 128.
        let android = slice_enveloped_rstb(&full, RstbTargetProfile::AndroidVulkan).unwrap();
        assert!(android.len() < full.len());
        let android_idx = RstbIndex::parse(&android).unwrap();
        assert!(android_idx.variant(VULKAN_SPIRV_SOURCE_TARGET).is_some());
        assert!(
            android_idx
                .variant(VULKAN_SPIRV_BINDING_MAP_TARGET)
                .is_some()
        );
        assert!(android_idx.supplemental_reflection().is_none());
        assert!(android_idx.variant(WGSL_SOURCE_TARGET).is_none());
        assert!(android_idx.variant(APPLE_METAL_SOURCE_TARGET).is_none());
        assert_eq!(android_idx.texture_sampler_pairs().len(), 1);
        assert!(!android_idx.entry_bindings().is_empty());
        assert_eq!(
            android_idx.decode_nux_interface().unwrap(),
            Some(sample_interface())
        );

        let android_prov =
            unsafe { GpuCanvasShaderProvenance::for_verified_artifact_bytes_unchecked(&android) }
                .unwrap();
        assert!(
            GpuCanvasVulkanSpirVShader::decode("fx", &android, full_provenance, 2).is_err(),
            "unsliced provenance must not authorize sliced Vulkan bytes"
        );
        assert!(
            decode_hook_artifact(
                2,
                &android,
                None,
                GpuCanvasShaderProfile::TrustedVulkanSpirV
            )
            .is_err(),
            "missing provenance must fail closed on sliced Vulkan bytes"
        );
        let decoded_vk = decode_hook_artifact(
            2,
            &android,
            Some(android_prov),
            GpuCanvasShaderProfile::TrustedVulkanSpirV,
        )
        .expect("AndroidVulkan slice decodes under matching provenance");
        assert!(matches!(
            decoded_vk,
            GpuCanvasShaderArtifact::TrustedVulkanSpirV(_)
        ));

        // Web: keeps WebGPU + WebGL2 + pairs + entry bindings + NXIF, drops Metal/Vulkan/section 128.
        let web = slice_enveloped_rstb(&full, RstbTargetProfile::Web).unwrap();
        assert!(web.len() < full.len());
        let web_idx = RstbIndex::parse(&web).unwrap();
        assert!(web_idx.variant(WGSL_SOURCE_TARGET).is_some());
        assert!(web_idx.variant(WGSL_BINDING_MAP_TARGET).is_some());
        assert!(web_idx.variant(WEBGL2_SOURCE_TARGET).is_some());
        assert!(web_idx.variant(WEBGL2_BINDING_MAP_TARGET).is_some());
        assert!(web_idx.variant(WEBGL2_VERTEX_FIXUP_TARGET).is_some());
        assert!(web_idx.variant(WEBGL2_FRAGMENT_FIXUP_TARGET).is_some());
        assert!(web_idx.variant(APPLE_METAL_SOURCE_TARGET).is_none());
        assert!(web_idx.variant(VULKAN_SPIRV_SOURCE_TARGET).is_none());
        assert!(web_idx.supplemental_reflection().is_none());
        assert_eq!(
            web_idx.decode_nux_interface().unwrap(),
            Some(sample_interface())
        );

        assert!(matches!(
            decode_hook_artifact(3, &web, None, GpuCanvasShaderProfile::WebGpu).unwrap(),
            GpuCanvasShaderArtifact::WebGpu(_)
        ));
        assert!(matches!(
            decode_hook_artifact(3, &web, None, GpuCanvasShaderProfile::WebGl2).unwrap(),
            GpuCanvasShaderArtifact::WebGl2(_)
        ));
    }

    #[test]
    fn slice_rejects_malformed_truncated_signed_oversized_and_incomplete_envelopes() {
        let full = synthetic_enveloped_all_targets();
        let bare = &full[1..];

        // Empty input.
        assert!(slice_enveloped_rstb(&[], RstbTargetProfile::All).is_err());
        assert!(slice_rstb(&[], RstbTargetProfile::All).is_err());

        // Bare un-enveloped RSTB rejected by slice_enveloped_rstb.
        assert!(slice_enveloped_rstb(bare, RstbTargetProfile::All).is_err());

        // Non-zero unsigned envelope flags rejected.
        let mut nonzero_flags = full.clone();
        nonzero_flags[0] = 0x01;
        assert!(slice_enveloped_rstb(&nonzero_flags, RstbTargetProfile::All).is_err());

        // Signed envelope (`flags & 0x80 != 0`) rejected for all profiles.
        let mut signed = vec![0x80];
        signed.extend(std::iter::repeat_n(0xAA, ENVELOPE_SIGNATURE_BYTES));
        signed.extend_from_slice(bare);
        for profile in [
            RstbTargetProfile::All,
            RstbTargetProfile::AppleMetal,
            RstbTargetProfile::AndroidVulkan,
            RstbTargetProfile::Web,
        ] {
            assert!(slice_enveloped_rstb(&signed, profile).is_err());
        }

        // Oversized input rejected fail-closed.
        let oversized = vec![0u8; MAX_RSTB_BYTES + 1];
        assert!(slice_enveloped_rstb(&oversized, RstbTargetProfile::All).is_err());
        assert!(slice_rstb(&oversized, RstbTargetProfile::All).is_err());

        // Every truncated prefix fails closed.
        for len in 0..full.len() {
            assert!(
                slice_enveloped_rstb(&full[..len], RstbTargetProfile::AppleMetal).is_err(),
                "truncated length {len} must fail"
            );
        }

        // Trailing garbage byte fails closed.
        let mut trailing = full.clone();
        trailing.push(0x42);
        assert!(slice_enveloped_rstb(&trailing, RstbTargetProfile::All).is_err());

        // Bad magic / bad version fails closed.
        let mut bad_magic = full.clone();
        bad_magic[1] ^= 0xff;
        assert!(slice_enveloped_rstb(&bad_magic, RstbTargetProfile::All).is_err());
        let mut bad_version = full.clone();
        bad_version[5] = 5;
        assert!(slice_enveloped_rstb(&bad_version, RstbTargetProfile::All).is_err());

        // Duplicate variant target fails closed.
        let dup_target = encode_canonical_rstb(
            &[
                (APPLE_METAL_SOURCE_TARGET, b"a"),
                (APPLE_METAL_SOURCE_TARGET, b"b"),
            ],
            &[],
        )
        .unwrap();
        assert!(slice_rstb(&dup_target, RstbTargetProfile::All).is_err());

        // Overlapping / non-canonically packed blob offset fails closed.
        let mut aliased = encode_canonical_rstb(
            &[
                (APPLE_METAL_SOURCE_TARGET, b"aaaa"),
                (APPLE_METAL_BINDING_MAP_TARGET, b"bbbb"),
            ],
            &[(SUPPLEMENTAL_REFLECTION_SECTION, b"refl")],
        )
        .unwrap();
        // Set second descriptor's offset (byte 8 + 9 + 1 = 18..22) to 0 to alias first blob.
        aliased[18..22].copy_from_slice(&0u32.to_le_bytes());
        assert!(slice_rstb(&aliased, RstbTargetProfile::AppleMetal).is_err());

        // Duplicate section 128 or 129 fails closed even when slicing for AndroidVulkan.
        let dup_refl = encode_canonical_rstb(
            &[
                (VULKAN_SPIRV_SOURCE_TARGET, b"spv"),
                (VULKAN_SPIRV_BINDING_MAP_TARGET, b"map"),
            ],
            &[
                (SUPPLEMENTAL_REFLECTION_SECTION, b"r1"),
                (SUPPLEMENTAL_REFLECTION_SECTION, b"r2"),
            ],
        )
        .unwrap();
        assert!(slice_rstb(&dup_refl, RstbTargetProfile::AndroidVulkan).is_err());

        let dup_nxif = encode_canonical_rstb(
            &[
                (VULKAN_SPIRV_SOURCE_TARGET, b"spv"),
                (VULKAN_SPIRV_BINDING_MAP_TARGET, b"map"),
            ],
            &[
                (NUX_INTERFACE_SECTION, b"n1"),
                (NUX_INTERFACE_SECTION, b"n2"),
            ],
        )
        .unwrap();
        assert!(slice_rstb(&dup_nxif, RstbTargetProfile::AndroidVulkan).is_err());

        // Missing required target or missing section 128 fails closed.
        let web_only = slice_enveloped_rstb(&full, RstbTargetProfile::Web).unwrap();
        assert!(slice_enveloped_rstb(&web_only, RstbTargetProfile::AppleMetal).is_err());
        assert!(slice_enveloped_rstb(&web_only, RstbTargetProfile::AndroidVulkan).is_err());

        let metal_without_refl = encode_canonical_rstb(
            &[
                (APPLE_METAL_SOURCE_TARGET, b"msl"),
                (APPLE_METAL_BINDING_MAP_TARGET, b"map"),
            ],
            &[],
        )
        .unwrap();
        assert!(slice_rstb(&metal_without_refl, RstbTargetProfile::AppleMetal).is_err());

        // Header-only, empty-variant, and sidecar-only / incomplete containers fail closed even for All.
        let header_only = encode_canonical_rstb(&[], &[]).unwrap();
        assert!(slice_rstb(&header_only, RstbTargetProfile::All).is_err());
        let mut header_only_env = vec![0u8];
        header_only_env.extend_from_slice(&header_only);
        assert!(slice_enveloped_rstb(&header_only_env, RstbTargetProfile::All).is_err());
        let empty_only = encode_canonical_rstb(&[(WGSL_SOURCE_TARGET, b"")], &[]).unwrap();
        assert!(slice_rstb(&empty_only, RstbTargetProfile::All).is_err());
        let sidecar_only =
            encode_canonical_rstb(&[(WGSL_BINDING_MAP_TARGET, b"map")], &[]).unwrap();
        assert!(slice_rstb(&sidecar_only, RstbTargetProfile::All).is_err());
        let source_without_map =
            encode_canonical_rstb(&[(WGSL_SOURCE_TARGET, b"wgsl")], &[]).unwrap();
        assert!(slice_rstb(&source_without_map, RstbTargetProfile::All).is_err());
        let metal_without_refl_all = encode_canonical_rstb(
            &[
                (APPLE_METAL_SOURCE_TARGET, b"msl"),
                (APPLE_METAL_BINDING_MAP_TARGET, b"map"),
            ],
            &[],
        )
        .unwrap();
        assert!(slice_rstb(&metal_without_refl_all, RstbTargetProfile::All).is_err());

        // Removing section 128 from a multi-target shader must fail closed under All (incomplete Metal backend),
        // even though WebGPU/WebGL2/Vulkan are complete.
        let entries = [(0u8, "vs_main", "vs_main"), (1u8, "fs_main", "fs_main")];
        let wgsl_blob = whole_module_container(&entries, b"wgsl");
        let metal_blob = whole_module_container(&entries, b"msl");
        let bmap = empty_binding_map_v3();
        let multi_without_sec128 = encode_canonical_rstb(
            &[
                (WGSL_SOURCE_TARGET, &wgsl_blob),
                (WGSL_BINDING_MAP_TARGET, &bmap),
                (APPLE_METAL_SOURCE_TARGET, &metal_blob),
                (APPLE_METAL_BINDING_MAP_TARGET, &bmap),
            ],
            &[],
        )
        .unwrap();
        assert!(slice_rstb(&multi_without_sec128, RstbTargetProfile::All).is_err());
        assert!(slice_rstb(&multi_without_sec128, RstbTargetProfile::AppleMetal).is_err());

        // Oversized (> MAX_SHADER_MODULE_BYTES) retained WGSL or GLSL module fails closed.
        let oversized_wgsl =
            whole_module_container(&entries, &vec![b' '; MAX_SHADER_MODULE_BYTES + 1]);
        let oversized_wgsl_rstb = encode_canonical_rstb(
            &[
                (WGSL_SOURCE_TARGET, &oversized_wgsl),
                (WGSL_BINDING_MAP_TARGET, &bmap),
            ],
            &[],
        )
        .unwrap();
        assert!(slice_rstb(&oversized_wgsl_rstb, RstbTargetProfile::All).is_err());

        let oversized_glsl = per_entry_glsl_container(&[(
            1,
            "fs_main",
            "main",
            &vec![b' '; MAX_SHADER_MODULE_BYTES + 1],
        )]);
        let fixup = empty_gl_fixup();
        let oversized_web_rstb = encode_canonical_rstb(
            &[
                (WGSL_SOURCE_TARGET, &wgsl_blob),
                (WGSL_BINDING_MAP_TARGET, &bmap),
                (WEBGL2_SOURCE_TARGET, &oversized_glsl),
                (WEBGL2_BINDING_MAP_TARGET, &bmap),
                (WEBGL2_VERTEX_FIXUP_TARGET, &fixup),
                (WEBGL2_FRAGMENT_FIXUP_TARGET, &fixup),
            ],
            &[],
        )
        .unwrap();
        assert!(slice_rstb(&oversized_web_rstb, RstbTargetProfile::Web).is_err());

        // Empty (0-byte) required variant blob fails closed.
        let empty_vk_blob = encode_canonical_rstb(
            &[
                (VULKAN_SPIRV_SOURCE_TARGET, b""),
                (VULKAN_SPIRV_BINDING_MAP_TARGET, &bmap),
            ],
            &[],
        )
        .unwrap();
        assert!(slice_rstb(&empty_vk_blob, RstbTargetProfile::AndroidVulkan).is_err());

        // Corrupted retained payloads fail closed (binding-map version, NXIF magic, invalid UTF-8
        // or empty entry name, bad GL fixup, mismatched Metal supplemental reflection digest,
        // malformed texture-sampler pairs, and malformed entry-bindings).
        let mut bad_bmap = bmap.clone();
        bad_bmap[0] = 99;
        let bad_bmap_rstb = encode_canonical_rstb(
            &[
                (WGSL_SOURCE_TARGET, &wgsl_blob),
                (WGSL_BINDING_MAP_TARGET, &bad_bmap),
            ],
            &[],
        )
        .unwrap();
        assert!(slice_rstb(&bad_bmap_rstb, RstbTargetProfile::All).is_err());

        let bad_nxif_rstb = encode_canonical_rstb(
            &[
                (WGSL_SOURCE_TARGET, &wgsl_blob),
                (WGSL_BINDING_MAP_TARGET, &bmap),
            ],
            &[(NUX_INTERFACE_SECTION, b"NOPE")],
        )
        .unwrap();
        assert!(slice_rstb(&bad_nxif_rstb, RstbTargetProfile::All).is_err());

        let mut bad_utf8_wgsl = vec![1u8, 0u8]; // 1 vertex entry
        bad_utf8_wgsl.extend_from_slice(&2u16.to_le_bytes());
        bad_utf8_wgsl.extend_from_slice(&[0xff, 0xfe]); // invalid UTF-8 logical name
        bad_utf8_wgsl.extend_from_slice(&7u16.to_le_bytes());
        bad_utf8_wgsl.extend_from_slice(b"vs_main");
        bad_utf8_wgsl.extend_from_slice(&4u32.to_le_bytes());
        bad_utf8_wgsl.extend_from_slice(b"wgsl");
        let bad_utf8_rstb = encode_canonical_rstb(
            &[
                (WGSL_SOURCE_TARGET, &bad_utf8_wgsl),
                (WGSL_BINDING_MAP_TARGET, &bmap),
            ],
            &[],
        )
        .unwrap();
        assert!(slice_rstb(&bad_utf8_rstb, RstbTargetProfile::All).is_err());

        let empty_name_wgsl = whole_module_container(&[(0, "", "vs_main")], b"wgsl");
        let empty_name_rstb = encode_canonical_rstb(
            &[
                (WGSL_SOURCE_TARGET, &empty_name_wgsl),
                (WGSL_BINDING_MAP_TARGET, &bmap),
            ],
            &[],
        )
        .unwrap();
        assert!(slice_rstb(&empty_name_rstb, RstbTargetProfile::All).is_err());

        let valid_glsl =
            per_entry_glsl_container(&[(1, "fs_main", "main", b"#version 300 es\nvoid main(){}")]);
        let bad_fixup_rstb = encode_canonical_rstb(
            &[
                (WGSL_SOURCE_TARGET, &wgsl_blob),
                (WGSL_BINDING_MAP_TARGET, &bmap),
                (WEBGL2_SOURCE_TARGET, &valid_glsl),
                (WEBGL2_BINDING_MAP_TARGET, &bmap),
                (WEBGL2_VERTEX_FIXUP_TARGET, &[9, 0, 0]),
                (WEBGL2_FRAGMENT_FIXUP_TARGET, &fixup),
            ],
            &[],
        )
        .unwrap();
        assert!(slice_rstb(&bad_fixup_rstb, RstbTargetProfile::Web).is_err());

        let mut bad_refl = build_metal_reflection(&metal_blob, &bmap);
        bad_refl[1] ^= 0xff; // corrupt target-2 SHA-256 digest
        let bad_refl_rstb = encode_canonical_rstb(
            &[
                (APPLE_METAL_SOURCE_TARGET, &metal_blob),
                (APPLE_METAL_BINDING_MAP_TARGET, &bmap),
            ],
            &[(SUPPLEMENTAL_REFLECTION_SECTION, &bad_refl)],
        )
        .unwrap();
        assert!(slice_rstb(&bad_refl_rstb, RstbTargetProfile::AppleMetal).is_err());

        let bad_pairs_rstb = encode_canonical_rstb(
            &[
                (WGSL_SOURCE_TARGET, &wgsl_blob),
                (WGSL_BINDING_MAP_TARGET, &bmap),
            ],
            &[(TEXTURE_SAMPLER_PAIR_SECTION, &[1, 0, 1])], // truncated pair
        )
        .unwrap();
        assert!(slice_rstb(&bad_pairs_rstb, RstbTargetProfile::All).is_err());

        let bad_entry_bindings_rstb = encode_canonical_rstb(
            &[
                (WGSL_SOURCE_TARGET, &wgsl_blob),
                (WGSL_BINDING_MAP_TARGET, &bmap),
            ],
            &[(ENTRY_BINDINGS_SECTION, &[1, 0, 0])], // truncated entry-bindings
        )
        .unwrap();
        assert!(slice_rstb(&bad_entry_bindings_rstb, RstbTargetProfile::All).is_err());

        // Oversized (>1 MiB) WGSL stripped when slicing to compact valid Metal/Vulkan succeeds.
        let valid_metal_refl = build_metal_reflection(&metal_blob, &bmap);
        let spv_blob = whole_module_container(&entries, &[0x03, 0x02, 0x23, 0x07]);
        let oversized_wgsl_with_native = encode_canonical_rstb(
            &[
                (WGSL_SOURCE_TARGET, &oversized_wgsl),
                (WGSL_BINDING_MAP_TARGET, &bmap),
                (APPLE_METAL_SOURCE_TARGET, &metal_blob),
                (APPLE_METAL_BINDING_MAP_TARGET, &bmap),
                (VULKAN_SPIRV_SOURCE_TARGET, &spv_blob),
                (VULKAN_SPIRV_BINDING_MAP_TARGET, &bmap),
            ],
            &[(SUPPLEMENTAL_REFLECTION_SECTION, &valid_metal_refl)],
        )
        .unwrap();
        assert!(slice_rstb(&oversized_wgsl_with_native, RstbTargetProfile::All).is_err());
        assert!(slice_rstb(&oversized_wgsl_with_native, RstbTargetProfile::AppleMetal).is_ok());
        assert!(
            slice_rstb(
                &oversized_wgsl_with_native,
                RstbTargetProfile::AndroidVulkan
            )
            .is_ok()
        );
    }
}
