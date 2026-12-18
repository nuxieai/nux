pub(crate) mod assemble;
mod glsl;
pub(crate) mod hooks;
mod metal;
pub(crate) mod nxif;
mod reflect;
pub(crate) mod rstb;
pub(crate) mod spatial;
mod vulkan;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ShaderAssemblyError(pub String);

impl std::fmt::Display for ShaderAssemblyError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "shader assembly error: {}", self.0)
    }
}

impl std::error::Error for ShaderAssemblyError {}

/// Validate one payload as the compiler's established exact WebGPU RSTB form.
///
/// Parsing alone is insufficient because the runtime accepts unknown sections,
/// aliasing descriptors, and backend variants this request does not emit.
/// Reassembling from the embedded authored WGSL proves the target set, whole
/// source table, identity binding map, entry bindings, texture-sampler pairs, source bytes,
/// and deterministic container encoding all agree.
pub(crate) fn validate_compiled_rstb(bytes: &[u8]) -> Result<(), String> {
    use assemble::{
        TARGET_WGSL_BINDING_MAP, TARGET_WGSL_SOURCE, assemble_shader_asset,
        reassemble_validated_hook_rstb,
    };
    use glsl::SECTION_TEXTURE_SAMPLER_PAIRS;
    use nux_ore_metal::rstb_entry_bindings::kRstbEntryBindingsTag;
    use nxif::{SECTION_NUX_INTERFACE, decode_shader_interface};
    use reflect::{decode_binding_map_blob, encode_binding_map_blob};
    use rstb::{
        decode_rstb_container, decode_whole_module_source_container,
        encode_whole_module_source_container,
    };

    let decoded = decode_rstb_container(bytes)
        .ok_or_else(|| "is not a complete canonical RSTB v4 container".to_string())?;
    let targets = decoded
        .variants
        .iter()
        .map(|variant| variant.target)
        .collect::<Vec<_>>();
    if targets != [TARGET_WGSL_SOURCE, TARGET_WGSL_BINDING_MAP] {
        return Err("does not contain the canonical WebGPU RSTB target set [0, 16]".into());
    }
    // Reassembly below proves the pairs, entry bindings, and optional NXIF are the source's own.
    if decoded.sections.iter().any(|section| {
        ![
            SECTION_TEXTURE_SAMPLER_PAIRS,
            kRstbEntryBindingsTag,
            SECTION_NUX_INTERFACE,
        ]
        .contains(&section.tag)
    }) {
        return Err("contains metadata sections not emitted by the WebGPU compiler".into());
    }
    let nxif_sections: Vec<_> = decoded
        .sections
        .iter()
        .filter(|section| section.tag == SECTION_NUX_INTERFACE)
        .collect();
    if nxif_sections.len() > 1 {
        return Err("contains duplicate NXIF metadata sections".into());
    }

    let source_variant = &decoded.variants[0];
    let whole = decode_whole_module_source_container(&source_variant.blob)
        .ok_or_else(|| "contains an invalid whole-module WGSL target".to_string())?;
    if whole.entries.is_empty()
        || whole.source.is_empty()
        || whole.entries.iter().any(|entry| {
            entry.logical.is_empty() || entry.physical != entry.logical || entry.stage > 2
        })
    {
        return Err("contains an incomplete whole-module WGSL target".into());
    }
    let canonical_source = encode_whole_module_source_container(&whole.entries, &whole.source)
        .ok_or_else(|| "contains a whole-module WGSL target outside wire limits".to_string())?;
    if canonical_source != source_variant.blob {
        return Err("contains a non-canonical whole-module WGSL target".into());
    }

    let binding_map_variant = &decoded.variants[1];
    let binding_map = decode_binding_map_blob(&binding_map_variant.blob)
        .ok_or_else(|| "contains an invalid WGSL identity binding map".to_string())?;
    if encode_binding_map_blob(&binding_map) != binding_map_variant.blob {
        return Err("contains a non-canonical WGSL identity binding map".into());
    }

    let source = std::str::from_utf8(&whole.source)
        .map_err(|_| "contains non-UTF-8 WGSL source bytes".to_string())?;
    let expected = if let Some(nxif_section) = nxif_sections.first() {
        let claimed = decode_shader_interface(&nxif_section.payload)
            .ok_or_else(|| "contains an invalid NXIF shader interface section".to_string())?;
        reassemble_validated_hook_rstb(source, &claimed, false)
            .map_err(|error| format!("contains invalid hook WGSL: {error}"))?
    } else {
        assemble_shader_asset(source)
            .map_err(|error| format!("contains invalid authored WGSL: {error}"))?
    };
    if expected != bytes {
        return Err(
            "does not match the authored WGSL entry points and identity binding map".into(),
        );
    }
    Ok(())
}

/// Validate the established WebGPU-only request, the canonical 6-target Web
/// slice (WebGPU + WebGL2), or the additive 10-target browser-plus-native
/// publish artifact. Selecting by the exact target table preserves old-editor
/// compatibility while ensuring each accepted shape is reproducible
/// byte-for-byte from its embedded authored WGSL.
pub(crate) fn validate_compiled_or_publish_rstb(bytes: &[u8]) -> Result<(), String> {
    use assemble::{
        TARGET_WGSL_BINDING_MAP, TARGET_WGSL_SOURCE, assemble_publish_shader_asset,
        reassemble_validated_hook_rstb,
    };
    use glsl::{
        TARGET_GLSL_BINDING_MAP, TARGET_GLSL_FRAGMENT_FIXUP, TARGET_GLSL_SOURCE,
        TARGET_GLSL_VERTEX_FIXUP,
    };
    use metal::{TARGET_METAL_BINDING_MAP, TARGET_METAL_SOURCE};
    use nxif::{SECTION_NUX_INTERFACE, decode_shader_interface};
    use rstb::{
        RstbTargetProfile, decode_rstb_container, decode_whole_module_source_container,
        slice_rstb_container,
    };
    use vulkan::{TARGET_VULKAN_SPIRV_BINDING_MAP, TARGET_VULKAN_SPIRV_SOURCE};

    let Some(decoded) = decode_rstb_container(bytes) else {
        return validate_compiled_rstb(bytes);
    };
    let targets = decoded
        .variants
        .iter()
        .map(|variant| variant.target)
        .collect::<Vec<_>>();
    let web_targets = [
        TARGET_WGSL_SOURCE,
        TARGET_WGSL_BINDING_MAP,
        TARGET_GLSL_SOURCE,
        TARGET_GLSL_BINDING_MAP,
        TARGET_GLSL_VERTEX_FIXUP,
        TARGET_GLSL_FRAGMENT_FIXUP,
    ];
    let publish_targets = [
        TARGET_WGSL_SOURCE,
        TARGET_WGSL_BINDING_MAP,
        TARGET_GLSL_SOURCE,
        TARGET_GLSL_BINDING_MAP,
        TARGET_GLSL_VERTEX_FIXUP,
        TARGET_GLSL_FRAGMENT_FIXUP,
        TARGET_METAL_SOURCE,
        TARGET_METAL_BINDING_MAP,
        TARGET_VULKAN_SPIRV_SOURCE,
        TARGET_VULKAN_SPIRV_BINDING_MAP,
    ];
    let is_web_slice = targets == web_targets;
    if !is_web_slice && targets != publish_targets {
        return validate_compiled_rstb(bytes);
    }

    let whole = decode_whole_module_source_container(&decoded.variants[0].blob)
        .ok_or_else(|| "contains an invalid whole-module WGSL target".to_string())?;
    let source = std::str::from_utf8(&whole.source)
        .map_err(|_| "contains non-UTF-8 WGSL source bytes".to_string())?;
    let nxif_sections: Vec<_> = decoded
        .sections
        .iter()
        .filter(|section| section.tag == SECTION_NUX_INTERFACE)
        .collect();
    if nxif_sections.len() > 1 {
        return Err("contains duplicate NXIF metadata sections".into());
    }
    let expected_publish = if let Some(nxif_section) = nxif_sections.first() {
        let claimed = decode_shader_interface(&nxif_section.payload)
            .ok_or_else(|| "contains an invalid NXIF shader interface section".to_string())?;
        reassemble_validated_hook_rstb(source, &claimed, true)
            .map_err(|error| format!("contains invalid publish hook WGSL: {error}"))?
    } else {
        assemble_publish_shader_asset(source)
            .map_err(|error| format!("contains invalid publish WGSL: {error}"))?
    };
    let expected = if is_web_slice {
        slice_rstb_container(&expected_publish, RstbTargetProfile::Web)
            .map_err(|error| format!("contains invalid Web-sliced WGSL: {error}"))?
    } else {
        expected_publish
    };
    if expected != bytes {
        return Err(if is_web_slice {
            "does not match the canonical WebGPU and WebGL2 Web shader slice".into()
        } else {
            "does not match the canonical WebGPU, WebGL2, Apple Metal, and Vulkan publish artifact"
                .into()
        });
    }
    Ok(())
}
