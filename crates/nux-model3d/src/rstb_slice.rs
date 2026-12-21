use std::env;

const RSTB_MAGIC: u32 = 0x5253_5442;
const RSTB_VERSION: u16 = 4;
const WGSL_SOURCE_TARGET: u8 = 0;
const WGSL_BINDING_MAP_TARGET: u8 = 16;
const WEBGL2_SOURCE_TARGET: u8 = 1;
const WEBGL2_BINDING_MAP_TARGET: u8 = 11;
const WEBGL2_VERTEX_FIXUP_TARGET: u8 = 14;
const WEBGL2_FRAGMENT_FIXUP_TARGET: u8 = 15;
const APPLE_METAL_SOURCE_TARGET: u8 = 2;
const APPLE_METAL_BINDING_MAP_TARGET: u8 = 10;
const VULKAN_SPIRV_SOURCE_TARGET: u8 = 5;
const VULKAN_SPIRV_BINDING_MAP_TARGET: u8 = 13;
const TEXTURE_SAMPLER_PAIR_SECTION: u8 = 1;
const ENTRY_BINDINGS_SECTION: u8 = 2;
const SUPPLEMENTAL_REFLECTION_SECTION: u8 = 128;
const NUX_INTERFACE_SECTION: u8 = 129;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TargetProfile {
    All,
    Web,
    WebWgsl,
    WebGlsl,
    AppleMetal,
    AndroidVulkan,
}

impl TargetProfile {
    #[allow(dead_code)]
    pub(crate) fn from_cargo_target() -> Self {
        let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
        let os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
        let force_all = env::var_os("CARGO_FEATURE_BUILTIN_SHADERS_ALL").is_some();
        let need_wgsl = env::var_os("CARGO_FEATURE_BUILTIN_SHADERS_WGSL").is_some();
        let need_glsl = env::var_os("CARGO_FEATURE_BUILTIN_SHADERS_GLSL").is_some();
        let need_spirv = env::var_os("CARGO_FEATURE_BUILTIN_SHADERS_SPIRV").is_some();
        if force_all {
            Self::All
        } else if arch == "wasm32" {
            match (need_wgsl, need_glsl) {
                (true, false) => Self::WebWgsl,
                (false, true) => Self::WebGlsl,
                (true, true) | (false, false) => Self::Web,
            }
        } else if need_wgsl {
            Self::All
        } else if os == "ios" {
            if need_spirv {
                Self::All
            } else {
                Self::AppleMetal
            }
        } else if os == "android" {
            Self::AndroidVulkan
        } else {
            Self::All
        }
    }

    fn retains_variant(self, target: u8) -> bool {
        match self {
            Self::All => true,
            Self::Web => matches!(
                target,
                WGSL_SOURCE_TARGET
                    | WGSL_BINDING_MAP_TARGET
                    | WEBGL2_SOURCE_TARGET
                    | WEBGL2_BINDING_MAP_TARGET
                    | WEBGL2_VERTEX_FIXUP_TARGET
                    | WEBGL2_FRAGMENT_FIXUP_TARGET
            ),
            Self::WebWgsl => matches!(target, WGSL_SOURCE_TARGET | WGSL_BINDING_MAP_TARGET),
            Self::WebGlsl => matches!(
                target,
                WEBGL2_SOURCE_TARGET
                    | WEBGL2_BINDING_MAP_TARGET
                    | WEBGL2_VERTEX_FIXUP_TARGET
                    | WEBGL2_FRAGMENT_FIXUP_TARGET
            ),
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
        }
    }

    fn retains_section(self, tag: u8) -> bool {
        match self {
            Self::All => true,
            Self::AppleMetal => matches!(
                tag,
                TEXTURE_SAMPLER_PAIR_SECTION
                    | ENTRY_BINDINGS_SECTION
                    | SUPPLEMENTAL_REFLECTION_SECTION
                    | NUX_INTERFACE_SECTION
            ),
            Self::Web | Self::WebWgsl | Self::WebGlsl | Self::AndroidVulkan => matches!(
                tag,
                TEXTURE_SAMPLER_PAIR_SECTION | ENTRY_BINDINGS_SECTION | NUX_INTERFACE_SECTION
            ),
        }
    }
}

pub(crate) fn slice_enveloped_rstb(raw: &[u8], profile: TargetProfile, name: &str) -> Vec<u8> {
    if profile == TargetProfile::All {
        return raw.to_vec();
    }
    assert!(
        raw.len() >= 9 && raw[0] == 0,
        "{name}: expected unsigned-enveloped RSTB v4"
    );
    let data = &raw[1..];
    let magic = u32::from_le_bytes(data[0..4].try_into().unwrap());
    let version = u16::from_le_bytes(data[4..6].try_into().unwrap());
    assert!(
        magic == RSTB_MAGIC && version == RSTB_VERSION,
        "{name}: invalid RSTB header"
    );
    let variant_count = usize::from(data[6]);
    let section_count = usize::from(data[7]);
    let mut pos = 8usize;

    let mut descriptors = Vec::with_capacity(variant_count);
    for _ in 0..variant_count {
        let target = data[pos];
        let offset = u32::from_le_bytes(data[pos + 1..pos + 5].try_into().unwrap()) as usize;
        let size = u32::from_le_bytes(data[pos + 5..pos + 9].try_into().unwrap()) as usize;
        pos += 9;
        descriptors.push((target, offset, size));
    }

    let mut kept_sections = Vec::with_capacity(section_count);
    for _ in 0..section_count {
        let tag = data[pos];
        let length = usize::from(u16::from_le_bytes(
            data[pos + 1..pos + 3].try_into().unwrap(),
        ));
        pos += 3;
        let payload = &data[pos..pos + length];
        pos += length;
        if profile.retains_section(tag) {
            kept_sections.push((tag, payload));
        }
    }

    let blob_data = &data[pos..];
    let mut kept_variants = Vec::with_capacity(variant_count);
    for (target, offset, size) in descriptors {
        let blob = &blob_data[offset..offset + size];
        if profile.retains_variant(target) {
            kept_variants.push((target, blob));
        }
    }
    assert!(
        !kept_variants.is_empty(),
        "{name}: target profile retained zero RSTB variants"
    );

    let mut out = Vec::new();
    out.push(0u8);
    out.extend_from_slice(&RSTB_MAGIC.to_le_bytes());
    out.extend_from_slice(&RSTB_VERSION.to_le_bytes());
    out.push(u8::try_from(kept_variants.len()).expect("variant count fits in u8"));
    out.push(u8::try_from(kept_sections.len()).expect("section count fits in u8"));

    let mut running_offset = 0u32;
    for &(target, blob) in &kept_variants {
        let size = u32::try_from(blob.len()).expect("variant blob fits in u32");
        out.push(target);
        out.extend_from_slice(&running_offset.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        running_offset = running_offset
            .checked_add(size)
            .expect("RSTB blob offset overflow");
    }
    for &(tag, payload) in &kept_sections {
        let length = u16::try_from(payload.len()).expect("section payload fits in u16");
        out.push(tag);
        out.extend_from_slice(&length.to_le_bytes());
        out.extend_from_slice(payload);
    }
    for &(_, blob) in &kept_variants {
        out.extend_from_slice(blob);
    }
    out
}
