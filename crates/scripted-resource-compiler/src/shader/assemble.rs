//! Exact browser and publish `ShaderAsset` assembly.
//!
//! The pinned C++ runtime selects `ShaderTarget::wgsl` (`0`) in
//! `ContextWGPU::shaderTarget`, parses it with `parseWholeModuleContainer`, and
//! requires the paired WGSL identity `BindingMap` sidecar (`16`) in
//! `buildShaderEntries`. WebGL2 selects per-entry GLSL target `1`, target-11
//! binding metadata, and target-14/15 GL link fixups. One trusted compiler
//! emits one self-contained artifact per browser renderer so ProductHost only
//! downloads the bytes its selected backend can consume. Published artifacts
//! additionally carry Vulkan's whole-module SPIR-V target `5` and compact
//! binding-map sidecar `13`.
//!
//! Target 0 emits no tag-1 texture/sampler-pair section. Those pairs support
//! GLSL's combined-sampler lowering; direct WGSL keeps texture and sampler
//! bindings independent, and the pinned C++ WebGPU layout path
//! (`ore_wgpu_layout.hpp`) is driven entirely by the target-16 `BindingMap`.

use naga::valid::{Capabilities, ValidationFlags, Validator};
use nux_ore_metal::rstb_entry_bindings::{
    RstbEntryBindings, encodeEntryBindings, kRstbEntryBindingsTag,
};

use crate::shader::ShaderAssemblyError;
use crate::shader::glsl::{
    SECTION_TEXTURE_SAMPLER_PAIRS, TARGET_GLSL_BINDING_MAP, TARGET_GLSL_FRAGMENT_FIXUP,
    TARGET_GLSL_SOURCE, TARGET_GLSL_VERTEX_FIXUP, assemble_webgl2, encode_texture_sampler_pairs,
};
use crate::shader::hooks::{
    ShaderGeometryKind, ShaderHookKind, prepare_hook_wgsl,
    prepare_hook_wgsl_without_layer_subrect,
};
use crate::shader::metal::{
    SECTION_SUPPLEMENTAL_REFLECTION, TARGET_METAL_BINDING_MAP, TARGET_METAL_SOURCE,
    assemble_metal,
};
use crate::shader::nxif::{
    SECTION_NUX_INTERFACE, ShaderInterface, ShaderPassSpec, encode_shader_interface,
    pass_reads_upstream_pass, reflect_shader_interface, select_pass_vertex_entry_index,
};
use crate::shader::reflect::{
    encode_binding_map_blob, identity_binding_map_entries, reflect_validated_bindings,
};
use crate::shader::rstb::{
    MAX_SHADER_MODULE_BYTES, RstbSection, RstbVariant, WholeModuleEntry,
    encode_per_entry_source_container, encode_rstb_container, encode_whole_module_source_container,
};
use crate::shader::vulkan::{
    TARGET_VULKAN_SPIRV_BINDING_MAP, TARGET_VULKAN_SPIRV_SOURCE, assemble_vulkan,
};

pub(crate) const TARGET_WGSL_SOURCE: u8 = 0;
pub(crate) const TARGET_WGSL_BINDING_MAP: u8 = 16;
const MAX_RSTB_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BrowserShaderArtifacts {
    pub web_gpu_rstb: Vec<u8>,
    pub web_gl2_rstb: Vec<u8>,
}

struct BrowserAssembly {
    web_gpu_variants: Vec<RstbVariant>,
    web_gl2_variants: Vec<RstbVariant>,
    /// The asset's own sections, which every target reads: today its
    /// texture-sampler pairs and each entry's resource usage.
    sections: Vec<RstbSection>,
}

fn stage_index(stage: naga::ShaderStage) -> Result<u8, ShaderAssemblyError> {
    match stage {
        naga::ShaderStage::Vertex => Ok(0),
        naga::ShaderStage::Fragment => Ok(1),
        naga::ShaderStage::Compute => Ok(2),
        other => Err(ShaderAssemblyError(format!(
            "unsupported WGSL shader stage {other:?}"
        ))),
    }
}

fn entry_bindings_section(
    module: &naga::Module,
    info: &naga::valid::ModuleInfo,
) -> Result<RstbSection, ShaderAssemblyError> {
    let entries = module
        .entry_points
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let bindings = module
                .global_variables
                .iter()
                .filter_map(|(handle, global)| {
                    let binding = global.binding.as_ref()?;
                    (!info.get_entry_point(index)[handle].is_empty())
                        .then_some(((binding.group << 8) | binding.binding) as u16)
                })
                .collect::<Vec<_>>();
            if bindings.len() > u8::MAX as usize {
                return Err(ShaderAssemblyError(format!(
                    "WGSL entry '{}' exceeds the 255-resource binding limit",
                    entry.name
                )));
            }
            Ok(RstbEntryBindings {
                stage: stage_index(entry.stage)?,
                name: entry.name.as_str().into(),
                bindings,
                // Unknown pairs keep the module-wide texture-sampler pairs,
                // and the section's bytes stay as they were.
                pairs: Vec::new(),
                pairsKnown: false,
            })
        })
        .collect::<Result<Vec<_>, ShaderAssemblyError>>()?;
    let payload = encodeEntryBindings(&entries);
    if payload.is_empty() || payload.len() > u16::MAX as usize {
        return Err(ShaderAssemblyError(
            "WGSL entry bindings exceed RSTB v4 wire limits".into(),
        ));
    }
    Ok(RstbSection {
        tag: kRstbEntryBindingsTag,
        payload,
    })
}

/// Assemble one bare, canonical RSTB v4 payload for the established WebGPU
/// request. Keep this narrow API for callers that predate browser fallback.
pub(crate) fn assemble_shader_asset(wgsl: &str) -> Result<Vec<u8>, ShaderAssemblyError> {
    Ok(assemble_browser_shader_artifacts(wgsl)?.web_gpu_rstb)
}

/// Assemble exact, bare, canonical RSTB v4 payloads for both browser runtimes.
///
/// Entry records follow authored declaration order. For WGSL the logical and
/// physical entry names are identical, and the shared source bytes are copied
/// verbatim from `wgsl`.
pub(crate) fn assemble_browser_shader_artifacts(
    wgsl: &str,
) -> Result<BrowserShaderArtifacts, ShaderAssemblyError> {
    let module = naga::front::wgsl::parse_str(wgsl)
        .map_err(|error| ShaderAssemblyError(error.emit_to_string(wgsl)))?;
    let mut validator = Validator::new(ValidationFlags::all(), Capabilities::all());
    let info = validator
        .validate(&module)
        .map_err(|error| ShaderAssemblyError(error.emit_to_string(wgsl)))?;

    if module.entry_points.is_empty() {
        return Err(ShaderAssemblyError(
            "WGSL module does not declare an entry point".into(),
        ));
    }
    let reflected = reflect_validated_bindings(&module, &info)?;
    let assembly = assemble_browser(&module, &info, &reflected, wgsl)?;
    Ok(BrowserShaderArtifacts {
        web_gpu_rstb: encode_rstb_container(&assembly.web_gpu_variants, &assembly.sections),
        web_gl2_rstb: encode_rstb_container(&assembly.web_gl2_variants, &assembly.sections),
    })
}

fn assemble_browser(
    module: &naga::Module,
    info: &naga::valid::ModuleInfo,
    reflected: &[crate::shader::reflect::ReflectedBinding],
    wgsl: &str,
) -> Result<BrowserAssembly, ShaderAssemblyError> {
    if wgsl.is_empty() || wgsl.len() > MAX_SHADER_MODULE_BYTES {
        return Err(ShaderAssemblyError(format!(
            "WGSL module size must be between 1 and {MAX_SHADER_MODULE_BYTES} bytes"
        )));
    }
    let entries = module
        .entry_points
        .iter()
        .map(|entry| {
            Ok(WholeModuleEntry {
                stage: stage_index(entry.stage)?,
                logical: entry.name.clone(),
                physical: entry.name.clone(),
            })
        })
        .collect::<Result<Vec<_>, ShaderAssemblyError>>()?;
    let source_blob = encode_whole_module_source_container(&entries, wgsl.as_bytes())
        .ok_or_else(|| ShaderAssemblyError("WGSL module exceeds RSTB v4 wire limits".into()))?;

    let binding_map = identity_binding_map_entries(reflected);
    let webgl2 = assemble_webgl2(module, info, reflected)?;
    if webgl2.entries.iter().any(|entry| {
        entry.stage != 2
            && (entry.source.is_empty() || entry.source.len() > MAX_SHADER_MODULE_BYTES)
    }) {
        return Err(ShaderAssemblyError(format!(
            "WebGL2 GLSL module size must be between 1 and {MAX_SHADER_MODULE_BYTES} bytes"
        )));
    }
    let glsl_source = encode_per_entry_source_container(&webgl2.entries)
        .ok_or_else(|| ShaderAssemblyError("GLSL entries exceed RSTB v4 wire limits".into()))?;
    let web_gpu_variants = vec![
        RstbVariant {
            target: TARGET_WGSL_SOURCE,
            blob: source_blob,
        },
        RstbVariant {
            target: TARGET_WGSL_BINDING_MAP,
            blob: encode_binding_map_blob(&binding_map),
        },
    ];
    let web_gl2_variants = vec![
        RstbVariant {
            target: TARGET_GLSL_SOURCE,
            blob: glsl_source,
        },
        RstbVariant {
            target: TARGET_GLSL_BINDING_MAP,
            blob: encode_binding_map_blob(&webgl2.binding_map),
        },
        RstbVariant {
            target: TARGET_GLSL_VERTEX_FIXUP,
            blob: webgl2.vertex_fixup,
        },
        RstbVariant {
            target: TARGET_GLSL_FRAGMENT_FIXUP,
            blob: webgl2.fragment_fixup,
        },
    ];
    // The pairs name WGSL's own groups and bindings, so they hold for every
    // target, as the published asset carries them.
    let mut sections = if webgl2.texture_sampler_pairs.is_empty() {
        Vec::new()
    } else {
        vec![RstbSection {
            tag: SECTION_TEXTURE_SAMPLER_PAIRS,
            payload: encode_texture_sampler_pairs(&webgl2.texture_sampler_pairs)?,
        }]
    };
    sections.push(entry_bindings_section(module, info)?);
    Ok(BrowserAssembly {
        web_gpu_variants,
        web_gl2_variants,
        sections,
    })
}

/// Assemble the trusted publish artifact once, with every target consumed by
/// this release: WebGPU, WebGL2, Apple Metal, and Vulkan. Browser edit-time
/// compilation remains on `assemble_browser_shader_artifacts`, so Naga's native
/// backends run only when publish actually needs native bytes.
pub(crate) fn assemble_publish_shader_asset(wgsl: &str) -> Result<Vec<u8>, ShaderAssemblyError> {
    let module = naga::front::wgsl::parse_str(wgsl)
        .map_err(|error| ShaderAssemblyError(error.emit_to_string(wgsl)))?;
    let mut validator = Validator::new(ValidationFlags::all(), Capabilities::all());
    let info = validator
        .validate(&module)
        .map_err(|error| ShaderAssemblyError(error.emit_to_string(wgsl)))?;
    if module.entry_points.is_empty() {
        return Err(ShaderAssemblyError(
            "WGSL module does not declare an entry point".into(),
        ));
    }

    let reflected = reflect_validated_bindings(&module, &info)?;
    let browser = assemble_browser(&module, &info, &reflected, wgsl)?;
    let metal = assemble_metal(&module, &info, &reflected)?;
    let vulkan = assemble_vulkan(&module, &info, &reflected)?;
    let mut variants = browser.web_gpu_variants;
    variants.extend(browser.web_gl2_variants);
    variants.extend([
        RstbVariant {
            target: TARGET_METAL_SOURCE,
            blob: metal.source_container,
        },
        RstbVariant {
            target: TARGET_METAL_BINDING_MAP,
            blob: metal.binding_map,
        },
        RstbVariant {
            target: TARGET_VULKAN_SPIRV_SOURCE,
            blob: vulkan.source_container,
        },
        RstbVariant {
            target: TARGET_VULKAN_SPIRV_BINDING_MAP,
            blob: vulkan.binding_map,
        },
    ]);
    let mut sections = browser.sections;
    sections.push(RstbSection {
        tag: SECTION_SUPPLEMENTAL_REFLECTION,
        payload: metal.supplemental_reflection,
    });
    let rstb = encode_rstb_container(&variants, &sections);
    if rstb.len() > MAX_RSTB_BYTES {
        return Err(ShaderAssemblyError(format!(
            "published ShaderAsset RSTB exceeds {MAX_RSTB_BYTES} bytes"
        )));
    }
    Ok(rstb)
}

/// Assemble one of the editor's own shaders for Apple Metal alone: its MSL,
/// binding map and reflection, as a published shader's Metal targets are
/// built.
pub(crate) fn assemble_built_in_metal_shader_asset(wgsl: &str) -> Result<Vec<u8>, ShaderAssemblyError> {
    let module = naga::front::wgsl::parse_str(wgsl)
        .map_err(|error| ShaderAssemblyError(error.emit_to_string(wgsl)))?;
    let mut validator = Validator::new(ValidationFlags::all(), Capabilities::all());
    let info = validator
        .validate(&module)
        .map_err(|error| ShaderAssemblyError(error.emit_to_string(wgsl)))?;
    if module.entry_points.is_empty() {
        return Err(ShaderAssemblyError(
            "WGSL module does not declare an entry point".into(),
        ));
    }
    let reflected = reflect_validated_bindings(&module, &info)?;
    let metal = assemble_metal(&module, &info, &reflected)?;
    let variants = [
        RstbVariant {
            target: TARGET_METAL_SOURCE,
            blob: metal.source_container,
        },
        RstbVariant {
            target: TARGET_METAL_BINDING_MAP,
            blob: metal.binding_map,
        },
    ];
    let sections = [
        entry_bindings_section(&module, &info)?,
        RstbSection {
            tag: SECTION_SUPPLEMENTAL_REFLECTION,
            payload: metal.supplemental_reflection,
        },
    ];
    Ok(encode_rstb_container(&variants, &sections))
}

#[derive(Debug, Clone, PartialEq)]
pub struct HookBrowserShaderArtifacts {
    pub web_gpu_rstb: Vec<u8>,
    pub web_gl2_rstb: Vec<u8>,
    pub interface: ShaderInterface,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HookPublishShaderArtifact {
    pub rstb: Vec<u8>,
    pub interface: ShaderInterface,
}

fn normalize_stage_interpolation(
    ty: &naga::TypeInner,
    interpolation: Option<naga::Interpolation>,
    sampling: Option<naga::Sampling>,
) -> (Option<naga::Interpolation>, Option<naga::Sampling>) {
    let is_int = matches!(
        ty,
        naga::TypeInner::Scalar(s)
            if matches!(s.kind, naga::ScalarKind::Sint | naga::ScalarKind::Uint)
    ) || matches!(
        ty,
        naga::TypeInner::Vector { scalar, .. }
            if matches!(scalar.kind, naga::ScalarKind::Sint | naga::ScalarKind::Uint)
    );
    let interp = interpolation.or(Some(if is_int {
        naga::Interpolation::Flat
    } else {
        naga::Interpolation::Perspective
    }));
    let samp = if interp == Some(naga::Interpolation::Flat) {
        None
    } else {
        sampling.or(Some(naga::Sampling::Center))
    };
    (interp, samp)
}

fn collect_stage_locations(
    module: &naga::Module,
    binding: Option<&naga::Binding>,
    ty: naga::Handle<naga::Type>,
    out: &mut std::collections::BTreeMap<
        u32,
        (
            naga::TypeInner,
            Option<naga::Interpolation>,
            Option<naga::Sampling>,
        ),
    >,
) {
    if let Some(naga::Binding::Location {
        location,
        interpolation,
        sampling,
        ..
    }) = binding
    {
        let inner = module.types[ty].inner.clone();
        let (interp, samp) = normalize_stage_interpolation(&inner, *interpolation, *sampling);
        out.insert(*location, (inner, interp, samp));
        return;
    }
    if let naga::TypeInner::Struct { members, .. } = &module.types[ty].inner {
        for member in members {
            if let Some(naga::Binding::Location {
                location,
                interpolation,
                sampling,
                ..
            }) = member.binding.as_ref()
            {
                let inner = module.types[member.ty].inner.clone();
                let (interp, samp) =
                    normalize_stage_interpolation(&inner, *interpolation, *sampling);
                out.insert(*location, (inner, interp, samp));
            }
        }
    }
}

fn validate_vs_fs_pair(
    module: &naga::Module,
    vs: &naga::EntryPoint,
    fs: &naga::EntryPoint,
) -> Result<(), ShaderAssemblyError> {
    let mut vertex_outputs = std::collections::BTreeMap::new();
    if let Some(result) = vs.function.result.as_ref() {
        collect_stage_locations(
            module,
            result.binding.as_ref(),
            result.ty,
            &mut vertex_outputs,
        );
    }

    let mut fragment_inputs = std::collections::BTreeMap::new();
    for arg in &fs.function.arguments {
        collect_stage_locations(
            module,
            arg.binding.as_ref(),
            arg.ty,
            &mut fragment_inputs,
        );
    }

    for (loc, (frag_ty, frag_interp, frag_samp)) in fragment_inputs {
        match vertex_outputs.get(&loc) {
            None => {
                return Err(ShaderAssemblyError(format!(
                    "fragment entry '{}' reads @location({loc}), which vertex entry '{}' does not output",
                    fs.name, vs.name
                )));
            }
            Some((vert_ty, _, _)) if vert_ty != &frag_ty => {
                return Err(ShaderAssemblyError(format!(
                    "fragment entry '{}' @location({loc}) type does not match vertex entry '{}' output",
                    fs.name, vs.name
                )));
            }
            Some((_, vert_interp, vert_samp))
                if vert_interp != &frag_interp || vert_samp != &frag_samp =>
            {
                return Err(ShaderAssemblyError(format!(
                    "fragment entry '{}' @location({loc}) interpolation qualifiers do not match vertex entry '{}' output",
                    fs.name, vs.name
                )));
            }
            Some(_) => {}
        }
    }

    // Validate fragment output matches the hook RGBA normalized float color target.
    let mut fragment_outputs = std::collections::BTreeMap::new();
    if let Some(result) = fs.function.result.as_ref() {
        collect_stage_locations(
            module,
            result.binding.as_ref(),
            result.ty,
            &mut fragment_outputs,
        );
    }
    match fragment_outputs.get(&0) {
        Some((
            naga::TypeInner::Vector {
                size: naga::VectorSize::Quad,
                scalar:
                    naga::Scalar {
                        kind: naga::ScalarKind::Float,
                        width: 4,
                    },
            },
            _,
            _,
        )) if fragment_outputs.len() == 1 => {}
        _ => {
            return Err(ShaderAssemblyError(format!(
                "fragment entry '{}' must output a single @location(0) vec4<f32> color attachment",
                fs.name
            )));
        }
    }
    Ok(())
}

pub(crate) fn validate_hook_stage_interface(
    module: &naga::Module,
    geometry: ShaderGeometryKind,
    passes: &[ShaderPassSpec],
) -> Result<(), ShaderAssemblyError> {
    if passes.is_empty() {
        let vs = module
            .entry_points
            .iter()
            .find(|ep| ep.stage == naga::ShaderStage::Vertex && ep.name == "vs_main")
            .ok_or_else(|| {
                ShaderAssemblyError("WGSL hook module must provide '@vertex fn vs_main'".into())
            })?;
        let fs = module
            .entry_points
            .iter()
            .find(|ep| ep.stage == naga::ShaderStage::Fragment && ep.name == "fs_main")
            .ok_or_else(|| {
                ShaderAssemblyError("WGSL hook module must provide '@fragment fn fs_main'".into())
            })?;
        validate_vs_fs_pair(module, vs, fs)?;
        if let Some(vs_inst) = module
            .entry_points
            .iter()
            .find(|ep| ep.stage == naga::ShaderStage::Vertex && ep.name == "vs_main_instanced")
        {
            validate_vs_fs_pair(module, vs_inst, fs)?;
        }
        if let Some(vs_deform) = module
            .entry_points
            .iter()
            .find(|ep| ep.stage == naga::ShaderStage::Vertex && ep.name == "vs_main_deformed")
        {
            validate_vs_fs_pair(module, vs_deform, fs)?;
        }
        return Ok(());
    }

    // Reject unannotated fragment entry points when multi-pass `@pass` directives are used.
    for ep in &module.entry_points {
        if ep.stage == naga::ShaderStage::Fragment
            && !passes.iter().any(|p| p.entry_point == ep.name)
        {
            return Err(ShaderAssemblyError(format!(
                "multi-pass shader declares '@fragment fn {}' without a preceding '/// @pass <name>' directive",
                ep.name
            )));
        }
    }

    for pass in passes {
        let fs = module
            .entry_points
            .iter()
            .find(|ep| ep.stage == naga::ShaderStage::Fragment && ep.name == pass.entry_point)
            .ok_or_else(|| {
                ShaderAssemblyError(format!(
                    "@pass '{}' references missing '@fragment fn {}'",
                    pass.name, pass.entry_point
                ))
            })?;
        let requires_quad_vs =
            geometry != ShaderGeometryKind::Quad && pass_reads_upstream_pass(pass);
        let vs_idx = select_pass_vertex_entry_index(module, Some(&pass.name), requires_quad_vs)?;
        let vs = &module.entry_points[vs_idx];
        validate_vs_fs_pair(module, vs, fs)?;
    }

    Ok(())
}

fn byte_offset_to_line_col(source: &str, byte_offset: usize) -> (usize, usize) {
    let mut clamped = byte_offset.min(source.len());
    while clamped > 0 && !source.is_char_boundary(clamped) {
        clamped -= 1;
    }
    let prefix = &source[..clamped];
    let line = prefix.bytes().filter(|&b| b == b'\n').count() + 1;
    let line_start = prefix.rfind('\n').map_or(0, |idx| idx + 1);
    let col = prefix[line_start..].chars().count() + 1;
    (line, col)
}

fn map_expanded_byte_to_authored(
    prepared: &crate::shader::hooks::PreparedHookWgsl,
    expanded_byte: usize,
) -> Option<usize> {
    if expanded_byte >= prepared.directive_range_in_expanded.start
        && expanded_byte < prepared.directive_range_in_expanded.end
    {
        return Some(expanded_byte - prepared.directive_range_in_expanded.start);
    }
    if expanded_byte >= prepared.authored_body_in_expanded.start
        && expanded_byte <= prepared.authored_body_in_expanded.end
    {
        return Some(
            prepared.authored_body_offset
                + (expanded_byte - prepared.authored_body_in_expanded.start),
        );
    }
    None
}

fn format_authored_location_header(
    authored: &str,
    prepared: &crate::shader::hooks::PreparedHookWgsl,
    span: naga::Span,
    message: &str,
) -> Option<String> {
    let range = span.to_range()?;
    let authored_byte = map_expanded_byte_to_authored(prepared, range.start)?;
    let (line, col) = byte_offset_to_line_col(authored, authored_byte);
    let line_text = authored.lines().nth(line.saturating_sub(1)).unwrap_or("");
    Some(format!(
        "wgsl:{line}:{col}: {message}\n  |\n{line} | {line_text}"
    ))
}

fn parse_and_validate_prepared_hook(
    authored: &str,
    prepared: &crate::shader::hooks::PreparedHookWgsl,
) -> Result<(naga::Module, naga::valid::ModuleInfo), ShaderAssemblyError> {
    let module = naga::front::wgsl::parse_str(&prepared.wgsl).map_err(|error| {
        if !prepared.rewrote_layer_subrect
            && let Some((span, _)) = error.labels().next()
            && let Some(formatted) =
                format_authored_location_header(authored, prepared, span, error.message())
        {
            return ShaderAssemblyError(formatted);
        }
        ShaderAssemblyError(error.emit_to_string(&prepared.wgsl))
    })?;
    let mut validator = Validator::new(ValidationFlags::all(), Capabilities::all());
    let info = validator.validate(&module).map_err(|error| {
        if !prepared.rewrote_layer_subrect
            && let Some((span, label)) = error.spans().next()
        {
            let msg = if label.is_empty() {
                error.as_inner().to_string()
            } else {
                format!("{}: {label}", error.as_inner())
            };
            if let Some(formatted) =
                format_authored_location_header(authored, prepared, *span, &msg)
            {
                return ShaderAssemblyError(formatted);
            }
        }
        ShaderAssemblyError(error.emit_to_string(&prepared.wgsl))
    })?;
    Ok((module, info))
}

fn parse_and_reflect_hook(
    authored: &str,
    hook: ShaderHookKind,
    geometry: ShaderGeometryKind,
) -> Result<(String, naga::Module, naga::valid::ModuleInfo, ShaderInterface), ShaderAssemblyError> {
    let mut prepared = prepare_hook_wgsl(authored, hook, geometry)?;
    let (module, info) = match parse_and_validate_prepared_hook(authored, &prepared) {
        Ok(ok) => ok,
        Err(_) if prepared.rewrote_layer_subrect => {
            // Re-run without `nux_layer` sub-rect rewriting so valid exotic shaders
            // fall back cleanly to exact-size capture and invalid shaders retain
            // byte-exact authored error locations.
            prepared = prepare_hook_wgsl_without_layer_subrect(authored, hook, geometry)?;
            parse_and_validate_prepared_hook(authored, &prepared)?
        }
        Err(err) => return Err(err),
    };
    if module.entry_points.is_empty() {
        return Err(ShaderAssemblyError(
            "WGSL hook module does not declare an entry point".into(),
        ));
    }
    validate_hook_stage_interface(&module, geometry, &prepared.passes)?;
    let interface = reflect_shader_interface(
        &module,
        &info,
        hook,
        geometry,
        prepared.has_inputs_struct,
        &prepared.annotations,
        &prepared.passes,
        prepared.material_directive,
    )?;
    let duplicate_g0_b0 = module
        .global_variables
        .iter()
        .filter(|(_, gv)| gv.binding.is_some_and(|b| b.group == 0 && b.binding == 0))
        .count()
        > 1;
    if prepared.rewrote_layer_subrect
        && (!interface.reads.supports_layer_subrect || duplicate_g0_b0)
    {
        // IR verification rejected sub-rect safety (e.g. shadowed `fn textureSample`)
        // or authored WGSL already declared `@group(0) @binding(0)` (e.g. a custom
        // vertex entry point binding `NuxFrame` under its own identifier). Discard
        // the textual rewrite so the published shader preserves 100% unmodified
        // authored bindings, coordinates, and the original 8-field `NuxFrame` struct.
        let fallback = prepare_hook_wgsl_without_layer_subrect(authored, hook, geometry)?;
        let (fb_module, fb_info) = parse_and_validate_prepared_hook(authored, &fallback)?;
        if fb_module.entry_points.is_empty() {
            return Err(ShaderAssemblyError(
                "WGSL hook module does not declare an entry point".into(),
            ));
        }
        validate_hook_stage_interface(&fb_module, geometry, &fallback.passes)?;
        let fb_interface = reflect_shader_interface(
            &fb_module,
            &fb_info,
            hook,
            geometry,
            fallback.has_inputs_struct,
            &fallback.annotations,
            &fallback.passes,
            fallback.material_directive,
        )?;
        return Ok((fallback.wgsl, fb_module, fb_info, fb_interface));
    }
    Ok((prepared.wgsl, module, info, interface))
}

/// Reassemble a validated expanded hook WGSL module into its exact canonical
/// WebGPU-only or 10-target publish RSTB container for canonical validation.
pub(crate) fn reassemble_validated_hook_rstb(
    expanded_wgsl: &str,
    claimed_interface: &ShaderInterface,
    publish: bool,
) -> Result<Vec<u8>, ShaderAssemblyError> {
    let module = naga::front::wgsl::parse_str(expanded_wgsl)
        .map_err(|error| ShaderAssemblyError(error.emit_to_string(expanded_wgsl)))?;
    let mut validator = Validator::new(ValidationFlags::all(), Capabilities::all());
    let info = validator
        .validate(&module)
        .map_err(|error| ShaderAssemblyError(error.emit_to_string(expanded_wgsl)))?;
    if module.entry_points.is_empty() {
        return Err(ShaderAssemblyError(
            "WGSL hook module does not declare an entry point".into(),
        ));
    }
    let declared_passes = crate::shader::hooks::parse_pass_directives(expanded_wgsl)?;
    validate_hook_stage_interface(&module, claimed_interface.geometry, &declared_passes)?;

    let stripped = crate::shader::hooks::strip_wgsl_comments(expanded_wgsl);
    let has_inputs = crate::shader::hooks::has_struct_inputs(&stripped);
    let annotations = if has_inputs {
        crate::shader::hooks::parse_inputs_annotations(expanded_wgsl)?
    } else {
        std::collections::BTreeMap::new()
    };
    let material_directive = if claimed_interface.hook_kind == ShaderHookKind::Material3d {
        crate::shader::hooks::parse_material3d_hook_directive(expanded_wgsl)?
    } else {
        crate::shader::hooks::ParsedMaterial3dDirective::default()
    };
    let mut derived = reflect_shader_interface(
        &module,
        &info,
        claimed_interface.hook_kind,
        claimed_interface.geometry,
        has_inputs,
        &annotations,
        &declared_passes,
        material_directive,
    )?;
    // Legacy artifacts compiled before `supports_layer_subrect` (bit 6) existed
    // leave bit 6 clear even for layer-independent `LayerEffect` shaders. Lowering
    // `derived` to `false` when `claimed` is `false` preserves canonical validation
    // of legacy artifacts (strictly safer exact-size capture at runtime), while
    // claiming `true` still requires full compiler IR proof (`derived == true`).
    if !claimed_interface.reads.supports_layer_subrect && derived.reads.supports_layer_subrect {
        derived.reads.supports_layer_subrect = false;
    }
    if &derived != claimed_interface {
        return Err(ShaderAssemblyError(
            "NXIF shader interface section does not match the embedded hook WGSL".into(),
        ));
    }

    let reflected = reflect_validated_bindings(&module, &info)?;
    let mut browser = assemble_browser(&module, &info, &reflected, expanded_wgsl)?;
    if !publish {
        browser.sections.push(RstbSection {
            tag: SECTION_NUX_INTERFACE,
            payload: encode_shader_interface(&derived)?,
        });
        return Ok(encode_rstb_container(
            &browser.web_gpu_variants,
            &browser.sections,
        ));
    }

    let metal = assemble_metal(&module, &info, &reflected)?;
    let vulkan = assemble_vulkan(&module, &info, &reflected)?;
    let mut variants = browser.web_gpu_variants;
    variants.extend(browser.web_gl2_variants);
    variants.extend([
        RstbVariant {
            target: TARGET_METAL_SOURCE,
            blob: metal.source_container,
        },
        RstbVariant {
            target: TARGET_METAL_BINDING_MAP,
            blob: metal.binding_map,
        },
        RstbVariant {
            target: TARGET_VULKAN_SPIRV_SOURCE,
            blob: vulkan.source_container,
        },
        RstbVariant {
            target: TARGET_VULKAN_SPIRV_BINDING_MAP,
            blob: vulkan.binding_map,
        },
    ]);
    let mut sections = browser.sections;
    sections.push(RstbSection {
        tag: SECTION_SUPPLEMENTAL_REFLECTION,
        payload: metal.supplemental_reflection,
    });
    sections.push(RstbSection {
        tag: SECTION_NUX_INTERFACE,
        payload: encode_shader_interface(&derived)?,
    });
    let rstb = encode_rstb_container(&variants, &sections);
    if rstb.len() > MAX_RSTB_BYTES {
        return Err(ShaderAssemblyError(format!(
            "published hook ShaderAsset RSTB exceeds {MAX_RSTB_BYTES} bytes"
        )));
    }
    Ok(rstb)
}

/// Fast reflection of a Primer hook shader without backend code generation.
pub(crate) fn reflect_hook_shader_interface(
    authored: &str,
    hook: ShaderHookKind,
    geometry: ShaderGeometryKind,
) -> Result<ShaderInterface, ShaderAssemblyError> {
    let (_, _, _, interface) = parse_and_reflect_hook(authored, hook, geometry)?;
    Ok(interface)
}

/// Assemble browser RSTB v4 payloads (WebGPU + WebGL2) for a Primer hook shader,
/// embedding the canonical `NXIF` reflection section (`tag = 129`).
pub(crate) fn assemble_hook_browser_artifacts(
    authored: &str,
    hook: ShaderHookKind,
    geometry: ShaderGeometryKind,
) -> Result<HookBrowserShaderArtifacts, ShaderAssemblyError> {
    let (wgsl, module, info, interface) = parse_and_reflect_hook(authored, hook, geometry)?;
    let reflected = reflect_validated_bindings(&module, &info)?;
    let mut browser = assemble_browser(&module, &info, &reflected, &wgsl)?;
    browser.sections.push(RstbSection {
        tag: SECTION_NUX_INTERFACE,
        payload: encode_shader_interface(&interface)?,
    });
    Ok(HookBrowserShaderArtifacts {
        web_gpu_rstb: encode_rstb_container(&browser.web_gpu_variants, &browser.sections),
        web_gl2_rstb: encode_rstb_container(&browser.web_gl2_variants, &browser.sections),
        interface,
    })
}

/// Assemble the canonical 10-target publish RSTB v4 payload (WebGPU, WebGL2,
/// Apple Metal, Vulkan SPIR-V) for a Primer hook shader, embedding `NXIF`.
pub(crate) fn assemble_hook_publish_artifact(
    authored: &str,
    hook: ShaderHookKind,
    geometry: ShaderGeometryKind,
) -> Result<HookPublishShaderArtifact, ShaderAssemblyError> {
    let (wgsl, module, info, interface) = parse_and_reflect_hook(authored, hook, geometry)?;
    let reflected = reflect_validated_bindings(&module, &info)?;
    let browser = assemble_browser(&module, &info, &reflected, &wgsl)?;
    let metal = assemble_metal(&module, &info, &reflected)?;
    let vulkan = assemble_vulkan(&module, &info, &reflected)?;
    let mut variants = browser.web_gpu_variants;
    variants.extend(browser.web_gl2_variants);
    variants.extend([
        RstbVariant {
            target: TARGET_METAL_SOURCE,
            blob: metal.source_container,
        },
        RstbVariant {
            target: TARGET_METAL_BINDING_MAP,
            blob: metal.binding_map,
        },
        RstbVariant {
            target: TARGET_VULKAN_SPIRV_SOURCE,
            blob: vulkan.source_container,
        },
        RstbVariant {
            target: TARGET_VULKAN_SPIRV_BINDING_MAP,
            blob: vulkan.binding_map,
        },
    ]);
    let mut sections = browser.sections;
    sections.push(RstbSection {
        tag: SECTION_SUPPLEMENTAL_REFLECTION,
        payload: metal.supplemental_reflection,
    });
    sections.push(RstbSection {
        tag: SECTION_NUX_INTERFACE,
        payload: encode_shader_interface(&interface)?,
    });
    let rstb = encode_rstb_container(&variants, &sections);
    if rstb.len() > MAX_RSTB_BYTES {
        return Err(ShaderAssemblyError(format!(
            "published hook ShaderAsset RSTB exceeds {MAX_RSTB_BYTES} bytes"
        )));
    }
    Ok(HookPublishShaderArtifact { rstb, interface })
}

/// Assemble one of the editor's own shaders for Vulkan alone: its
/// whole-module SPIR-V and binding map, with each entry's bindings. Like the
/// Metal build it binds straight through ORE, so sampled textures and
/// samplers are allowed beside uniform buffers.
pub(crate) fn assemble_built_in_vulkan_shader_asset(wgsl: &str) -> Result<Vec<u8>, ShaderAssemblyError> {
    let module = naga::front::wgsl::parse_str(wgsl)
        .map_err(|error| ShaderAssemblyError(error.emit_to_string(wgsl)))?;
    let mut validator = Validator::new(ValidationFlags::all(), Capabilities::all());
    let info = validator
        .validate(&module)
        .map_err(|error| ShaderAssemblyError(error.emit_to_string(wgsl)))?;
    if module.entry_points.is_empty() {
        return Err(ShaderAssemblyError(
            "WGSL module does not declare an entry point".into(),
        ));
    }
    let reflected = reflect_validated_bindings(&module, &info)?;
    let vulkan = assemble_vulkan(&module, &info, &reflected)?;
    let variants = [
        RstbVariant {
            target: TARGET_VULKAN_SPIRV_SOURCE,
            blob: vulkan.source_container,
        },
        RstbVariant {
            target: TARGET_VULKAN_SPIRV_BINDING_MAP,
            blob: vulkan.binding_map,
        },
    ];
    Ok(encode_rstb_container(&variants, &[entry_bindings_section(&module, &info)?]))
}

#[cfg(test)]
mod tests {
    use sha2::{Digest as _, Sha256};

    use super::*;
    use crate::shader::reflect::{
        SLOT_ABSENT, STAGE_FRAGMENT, STAGE_VERTEX, decode_binding_map_blob, resource_kind,
    };
    use crate::shader::rstb::{decode_rstb_container, decode_whole_module_source_container};

    const LOC_009_UBO_WGSL: &str = include_str!("../../fixtures/ubo_triangle.wgsl");

    fn variant(rstb: &crate::shader::rstb::DecodedRstb, target: u8) -> &RstbVariant {
        rstb.variants
            .iter()
            .find(|variant| variant.target == target)
            .expect("target is present")
    }

    #[test]
    fn metal_artifacts_keep_entry_bindings_and_supplemental_reflection_separate() {
        use nux_ore_metal::rstb_entry_bindings::decodeEntryBindings;

        for asset in [
            assemble_built_in_metal_shader_asset(LOC_009_UBO_WGSL).unwrap(),
            assemble_publish_shader_asset(LOC_009_UBO_WGSL).unwrap(),
        ] {
            let rstb = decode_rstb_container(&asset).expect("Metal RSTB decodes");
            let section = rstb.sections.iter().find(|section| section.tag == 2)
                .expect("upstream entry bindings use section 2");
            let mut entries = Vec::new();
            assert!(decodeEntryBindings(
                Some(&section.payload), section.payload.len(), &mut entries,
            ));
            assert_eq!(entries, vec![
                RstbEntryBindings { stage: 0, name: "vs_main".into(), bindings: vec![], ..Default::default() },
                RstbEntryBindings { stage: 1, name: "fs_main".into(), bindings: vec![0], ..Default::default() },
            ]);
            let reflection = rstb.sections.iter().find(|section| section.tag == 128)
                .expect("authenticated Metal reflection uses section 128");
            assert_eq!(reflection.payload[0], 1, "supplemental reflection version");
            assert_eq!(&reflection.payload[1..33], &Sha256::digest(
                &variant(&rstb, TARGET_METAL_SOURCE).blob,
            )[..]);
            assert_eq!(&reflection.payload[33..65], &Sha256::digest(
                &variant(&rstb, TARGET_METAL_BINDING_MAP).blob,
            )[..]);
        }
    }

    #[test]
    fn a_built_in_vulkan_shader_carries_spirv_its_binding_map_and_entry_bindings() {
        use nux_ore_metal::rstb_entry_bindings::decodeEntryBindings;

        let asset = assemble_built_in_vulkan_shader_asset(LOC_009_UBO_WGSL).unwrap();
        let rstb = decode_rstb_container(&asset).expect("Vulkan RSTB decodes");
        assert_eq!(
            rstb.variants.iter().map(|variant| variant.target).collect::<Vec<_>>(),
            vec![TARGET_VULKAN_SPIRV_SOURCE, TARGET_VULKAN_SPIRV_BINDING_MAP],
        );
        // The same SPIR-V and binding map a published asset carries.
        let published = decode_rstb_container(&assemble_publish_shader_asset(LOC_009_UBO_WGSL).unwrap())
            .expect("published RSTB decodes");
        for target in [TARGET_VULKAN_SPIRV_SOURCE, TARGET_VULKAN_SPIRV_BINDING_MAP] {
            assert_eq!(variant(&rstb, target).blob, variant(&published, target).blob);
        }
        let whole = decode_whole_module_source_container(&variant(&rstb, TARGET_VULKAN_SPIRV_SOURCE).blob)
            .expect("whole-module SPIR-V decodes");
        assert_eq!(&whole.source[..4], &0x0723_0203u32.to_le_bytes(), "SPIR-V magic");
        let section = rstb.sections.iter().find(|section| section.tag == kRstbEntryBindingsTag)
            .expect("entry bindings section");
        let mut entries = Vec::new();
        assert!(decodeEntryBindings(Some(&section.payload), section.payload.len(), &mut entries));
        assert_eq!(
            entries.iter().map(|entry| entry.name.as_bytes()).collect::<Vec<_>>(),
            [b"vs_main".as_slice(), b"fs_main"],
        );
    }

    #[test]
    fn loc_009_ubo_preserves_whole_wgsl_and_emits_fragment_visible_identity_map() {
        let artifacts = assemble_browser_shader_artifacts(LOC_009_UBO_WGSL)
            .expect("the minimized LOC-009 UBO shader assembles");
        let web_gpu = decode_rstb_container(&artifacts.web_gpu_rstb).expect("WebGPU RSTB decodes");
        let web_gl2 = decode_rstb_container(&artifacts.web_gl2_rstb).expect("WebGL2 RSTB decodes");
        assert_eq!(
            web_gpu
                .variants
                .iter()
                .map(|variant| variant.target)
                .collect::<Vec<_>>(),
            vec![TARGET_WGSL_SOURCE, TARGET_WGSL_BINDING_MAP],
        );
        assert_eq!(
            web_gl2
                .variants
                .iter()
                .map(|variant| variant.target)
                .collect::<Vec<_>>(),
            vec![
                TARGET_GLSL_SOURCE,
                TARGET_GLSL_BINDING_MAP,
                TARGET_GLSL_VERTEX_FIXUP,
                TARGET_GLSL_FRAGMENT_FIXUP,
            ],
        );
        for rstb in [&web_gpu, &web_gl2] {
            assert_eq!(rstb.sections.len(), 1);
            assert_eq!(rstb.sections[0].tag, kRstbEntryBindingsTag);
        }

        let source_blob = &variant(&web_gpu, TARGET_WGSL_SOURCE).blob;
        // Independent golden generated by the historical pinned-C++
        // `buildWholeModuleContainer` helper at f4bb3025e263.
        assert_eq!(
            format!("{:x}", Sha256::digest(source_blob)),
            "d17083726ee6375a32b993e3394eee60e13a8aa6f2a132f0653fb6488ba8eae9",
        );
        let whole =
            decode_whole_module_source_container(source_blob).expect("whole-module target decodes");
        assert_eq!(whole.source, LOC_009_UBO_WGSL.as_bytes());
        assert_eq!(
            whole
                .entries
                .iter()
                .map(|entry| (entry.stage, entry.logical.as_str(), entry.physical.as_str()))
                .collect::<Vec<_>>(),
            vec![(0, "vs_main", "vs_main"), (1, "fs_main", "fs_main")],
        );

        let binding_map_blob = &variant(&web_gpu, TARGET_WGSL_BINDING_MAP).blob;
        let mut runtime_map = nux_ore_metal::binding_map::BindingMap::default();
        assert!(nux_ore_metal::binding_map::BindingMap::fromBlob(
            Some(binding_map_blob),
            binding_map_blob.len(),
            Some(&mut runtime_map),
        ));
        assert_eq!(runtime_map.groupLayoutCount(), 1);
        assert_eq!(runtime_map.groupLayoutAt(0).group, 0);
        assert_ne!(runtime_map.groupLayoutAt(0).layoutId, 0);
        let binding_map = decode_binding_map_blob(binding_map_blob).expect("identity map decodes");
        assert_eq!(binding_map.len(), 1);
        let uniform = &binding_map[0];
        assert_eq!(uniform.kind, resource_kind::UNIFORM_BUFFER);
        assert_eq!(uniform.group, 0);
        assert_eq!(uniform.binding, 0);
        assert_eq!(uniform.backend_space, 0);
        assert_eq!(uniform.stage_mask, STAGE_FRAGMENT);
        assert_eq!(uniform.backend_slot, [SLOT_ABSENT, 0, SLOT_ABSENT]);
    }

    #[test]
    fn authored_entry_names_and_bytes_are_not_rewritten() {
        const CUSTOM: &str = "@vertex\nfn authored_vertex() -> @builtin(position) vec4<f32> {\n    return vec4<f32>(0.0);\n}\n\n@fragment\nfn authored_fragment() -> @location(0) vec4<f32> {\n    return vec4<f32>(1.0);\n}\n";
        let asset = assemble_shader_asset(CUSTOM).expect("custom names assemble");
        let rstb = decode_rstb_container(&asset).expect("RSTB decodes");
        let whole = decode_whole_module_source_container(&variant(&rstb, TARGET_WGSL_SOURCE).blob)
            .expect("whole module decodes");

        assert_eq!(whole.source, CUSTOM.as_bytes());
        assert_eq!(whole.entries[0].logical, "authored_vertex");
        assert_eq!(whole.entries[0].physical, "authored_vertex");
        assert_eq!(whole.entries[1].logical, "authored_fragment");
        assert_eq!(whole.entries[1].physical, "authored_fragment");
    }

    #[test]
    fn identity_slots_equal_nonzero_authored_binding_in_each_visible_stage() {
        const SHARED_UBO: &str = r#"
struct Uniforms { value: vec4<f32> }
@group(3) @binding(7) var<uniform> uniforms: Uniforms;

@vertex
fn vs_main() -> @builtin(position) vec4<f32> {
    return vec4<f32>(uniforms.value.xy, 0.0, 1.0);
}

@fragment
fn fs_main() -> @location(0) vec4<f32> {
    return uniforms.value;
}
"#;
        let asset = assemble_shader_asset(SHARED_UBO).expect("shared UBO assembles");
        let rstb = decode_rstb_container(&asset).expect("RSTB decodes");
        let binding_map = decode_binding_map_blob(&variant(&rstb, TARGET_WGSL_BINDING_MAP).blob)
            .expect("identity map decodes");
        assert_eq!(binding_map.len(), 1);
        assert_eq!(binding_map[0].stage_mask, STAGE_VERTEX | STAGE_FRAGMENT);
        assert_eq!(binding_map[0].backend_space, 3);
        assert_eq!(binding_map[0].backend_slot, [7, 7, SLOT_ABSENT]);
    }

    #[test]
    fn webgpu_carries_the_texture_sampler_pairs_so_ore_keeps_a_sampled_texture_filterable() {
        const TEXTURED: &str = r#"
@group(1) @binding(4) var image: texture_2d<f32>;
@group(1) @binding(5) var image_sampler: sampler;

@vertex
fn vs_main() -> @builtin(position) vec4<f32> {
    return vec4<f32>(0.0, 0.0, 0.0, 1.0);
}

@fragment
fn fs_main() -> @location(0) vec4<f32> {
    return textureSample(image, image_sampler, vec2<f32>(0.5));
}
"#;
        let artifacts =
            assemble_browser_shader_artifacts(TEXTURED).expect("textured WGSL assembles");
        let web_gpu = decode_rstb_container(&artifacts.web_gpu_rstb).expect("WebGPU RSTB decodes");
        let web_gl2 = decode_rstb_container(&artifacts.web_gl2_rstb).expect("WebGL2 RSTB decodes");

        // The pairs are the asset's own section, in WGSL's groups and
        // bindings, which every target reads, as the published asset
        // carries them: a count, then texture group and binding, sampler
        // group and binding.
        for rstb in [&web_gpu, &web_gl2] {
            assert_eq!(rstb.sections.len(), 2);
            assert_eq!(rstb.sections[0].tag, SECTION_TEXTURE_SAMPLER_PAIRS);
            assert_eq!(rstb.sections[0].payload, [1, 1, 4, 1, 5]);
        }
        // On WebGPU the texture and sampler stay their own rows.
        let binding_map_blob = &variant(&web_gpu, TARGET_WGSL_BINDING_MAP).blob;
        let binding_map = decode_binding_map_blob(binding_map_blob).expect("identity map decodes");
        assert_eq!(binding_map.len(), 2);
        assert_eq!((binding_map[0].group, binding_map[0].binding), (1, 4));
        assert_eq!(binding_map[0].backend_slot, [SLOT_ABSENT, 4, SLOT_ABSENT]);
        assert_eq!((binding_map[1].group, binding_map[1].binding), (1, 5));
        assert_eq!(binding_map[1].backend_slot, [SLOT_ABSENT, 5, SLOT_ABSENT]);

        // ORE takes a float texture no pair samples as unfilterable, and
        // WebGPU refuses a pipeline that reads it through a filtering
        // sampler; with the pairs the texture stays filterable.
        use nux_ore_metal::binding_map::{BindingMap, TextureSamplerPair, unsampledFloatTextureBindings};
        let mut runtime_map = BindingMap::default();
        assert!(BindingMap::fromBlob(
            Some(binding_map_blob),
            binding_map_blob.len(),
            Some(&mut runtime_map),
        ));
        let pairs = web_gpu.sections[0].payload[1..]
            .chunks_exact(4)
            .map(|pair| TextureSamplerPair {
                textureGroup: pair[0],
                textureBinding: pair[1],
                samplerGroup: pair[2],
                samplerBinding: pair[3],
            })
            .collect::<Vec<_>>();
        assert_eq!(unsampledFloatTextureBindings(&runtime_map, None, Some(&pairs), 1), Vec::<u32>::new());
        assert_eq!(unsampledFloatTextureBindings(&runtime_map, None, Some(&[]), 1), [4]);
    }

    #[test]
    fn assembly_is_deterministic() {
        let first = assemble_browser_shader_artifacts(LOC_009_UBO_WGSL).expect("first assembly");
        let second = assemble_browser_shader_artifacts(LOC_009_UBO_WGSL).expect("second assembly");
        assert_eq!(first, second);
    }

    #[test]
    fn nux_frame_ubo_layout_matches_96_byte_contract_including_layer_subrect() {
        use naga::proc::Layouter;

        let sample_fx = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return textureSample(nux_layer, nux_sampler, in.uv);
}
"#;
        let prepared = prepare_hook_wgsl(
            sample_fx,
            ShaderHookKind::LayerEffect,
            ShaderGeometryKind::Quad,
        )
        .expect("layer effect prepares");
        assert!(prepared.rewrote_layer_subrect);
        let module = naga::front::wgsl::parse_str(&prepared.wgsl).expect("parses");
        let mut layouter = Layouter::default();
        layouter.update(module.to_ctx()).expect("layout succeeds");

        let (frame_handle, _) = module
            .types
            .iter()
            .find(|(_, ty)| ty.name.as_deref() == Some("NuxFrame"))
            .expect("NuxFrame struct present");
        let naga::TypeInner::Struct { members, span } = &module.types[frame_handle].inner else {
            panic!("NuxFrame must be a struct");
        };
        assert_eq!(*span, 96, "NuxFrame must be exactly 96 bytes (6 x vec4<f32>)");
        let offsets: Vec<(&str, u32)> = members
            .iter()
            .map(|m| (m.name.as_deref().unwrap(), m.offset))
            .collect();
        assert_eq!(
            offsets,
            vec![
                ("time", 0),
                ("dt", 4),
                ("width", 8),
                ("height", 12),
                ("pixel_ratio", 16),
                ("pointer_x", 20),
                ("pointer_y", 24),
                ("pointer_down", 28),
                ("_nux_scroll", 32),
                ("_nux_pad0", 40),
                ("_nux_safe_area", 48),
                ("_nux_layer_uv_scale_min", 64),
                ("_nux_layer_uv_max", 80),
            ]
        );

        // Codex P2 regression: a raw expanded module whose `_nux_layer_uv` reads both
        // `_nux_layer_uv_scale_min` and `_nux_layer_uv_max` into unused locals and returns
        // the unmodified `uv` must NOT validate as `supports_layer_subrect = true`.
        let spoofed_expanded = r#"
struct NuxFrame {
    time: f32,
    dt: f32,
    width: f32,
    height: f32,
    pixel_ratio: f32,
    pointer_x: f32,
    pointer_y: f32,
    pointer_down: f32,
    _nux_scroll: vec2<f32>,
    _nux_pad0: vec2<f32>,
    _nux_safe_area: vec4<f32>,
    _nux_layer_uv_scale_min: vec4<f32>,
    _nux_layer_uv_max: vec4<f32>,
};
struct NuxVert {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};
@group(0) @binding(0) var<uniform> nux: NuxFrame;
@group(0) @binding(1) var nux_layer: texture_2d<f32>;
@group(0) @binding(2) var nux_sampler: sampler;
fn _nux_layer_uv(uv: vec2<f32>) -> vec2<f32> {
    let _unused_a = nux._nux_layer_uv_scale_min;
    let _unused_b = nux._nux_layer_uv_max;
    return uv;
}
@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> NuxVert {
    var out: NuxVert;
    out.pos = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    out.uv = vec2<f32>(0.0, 0.0);
    return out;
}
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return textureSample(nux_layer, nux_sampler, _nux_layer_uv(in.uv));
}
"#;
        let spoof_mod = naga::front::wgsl::parse_str(spoofed_expanded).expect("parses");
        let spoof_info = Validator::new(ValidationFlags::all(), Capabilities::all())
            .validate(&spoof_mod)
            .expect("validates");
        let spoof_iface = reflect_shader_interface(
            &spoof_mod,
            &spoof_info,
            ShaderHookKind::LayerEffect,
            ShaderGeometryKind::Quad,
            false,
            &std::collections::BTreeMap::new(),
            &[],
            Default::default(),
        )
        .expect("reflects");
        assert!(spoof_iface.reads.uses_layer);
        assert!(
            !spoof_iface.reads.supports_layer_subrect,
            "spoofed _nux_layer_uv with unused field reads must NEVER set supports_layer_subrect"
        );
    }

    #[test]
    fn material3d_nux_scene3d_and_shadow_ubo_layouts_match_exact_byte_contract() {
        use naga::proc::Layouter;

        let minimal_mat = r#"
/// @hook material3d
fn fs_material(in: NuxFrag3d) -> NuxMaterialOut {
    return nux_pbr_default(in);
}
"#;
        let prepared = prepare_hook_wgsl(
            minimal_mat,
            ShaderHookKind::Material3d,
            ShaderGeometryKind::Custom,
        )
        .expect("material3d prepares");
        let module = naga::front::wgsl::parse_str(&prepared.wgsl).expect("parses");
        let mut layouter = Layouter::default();
        layouter.update(module.to_ctx()).expect("layout succeeds");

        let (scene3d_handle, _) = module
            .types
            .iter()
            .find(|(_, ty)| ty.name.as_deref() == Some("NuxScene3d"))
            .expect("NuxScene3d struct present");
        let naga::TypeInner::Struct { members, span } = &module.types[scene3d_handle].inner else {
            panic!("NuxScene3d must be a struct");
        };
        assert_eq!(*span, 720, "NuxScene3d must be exactly 720 bytes (45 x vec4<f32>)");
        let offsets: Vec<(&str, u32)> = members
            .iter()
            .map(|m| (m.name.as_deref().unwrap(), m.offset))
            .collect();
        assert_eq!(
            offsets,
            vec![
                ("view_proj", 0),
                ("model", 64),
                ("shadow_view_proj", 128),
                ("camera_pos", 192),
                ("time", 208),
                ("dt", 212),
                ("width", 216),
                ("height", 220),
                ("base_color", 224),
                ("emissive_mr", 240),
                ("surface", 256),
                ("key_color", 272),
                ("fill_color", 288),
                ("rim_color", 304),
                ("base_uv_xform", 320),
                ("mr_uv_xform", 336),
                ("emissive_uv_xform", 352),
                ("normal_uv_xform", 368),
                ("occlusion_uv_xform", 384),
                ("uv_rotations", 400),
                ("pbr_extra", 416),
                ("uv_sets", 432),
                ("shadow_params", 448),
                ("lights", 464),
            ],
        );

        let shadow_wgsl = r#"
struct ShadowGlobals {
    light_view_proj: mat4x4<f32>,
    model: mat4x4<f32>,
};
@group(0) @binding(0) var<uniform> u: ShadowGlobals;
@vertex fn vs_main(@location(0) p: vec3<f32>) -> @builtin(position) vec4<f32> {
    return u.light_view_proj * (u.model * vec4<f32>(p, 1.0));
}
@fragment fn fs_main(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(p.z, 0.0, 0.0, 1.0);
}
"#;
        let smod = naga::front::wgsl::parse_str(shadow_wgsl).expect("shadow parses");
        let (sg_handle, _) = smod
            .types
            .iter()
            .find(|(_, ty)| ty.name.as_deref() == Some("ShadowGlobals"))
            .expect("ShadowGlobals struct");
        let naga::TypeInner::Struct { members: sm, span: sspan } = &smod.types[sg_handle].inner
        else {
            panic!("ShadowGlobals must be a struct");
        };
        assert_eq!(*sspan, 128);
        assert_eq!(sm[0].offset, 0);
        assert_eq!(sm[1].offset, 64);
    }

    #[test]
    fn material3d_compiles_all_4_backends_and_validates_for_all_variants() {
        use crate::shader::nxif::{Material3dFlags, NXIF_VERSION_V3, UniformFieldKind, decode_shader_interface};
        use crate::shader::validate_compiled_or_publish_rstb;

        let expected_publish_targets = vec![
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

        // 1. Minimal PBR Material3D: no vs_material, no Inputs, no Group 1 textures, no time read.
        let basic_pbr = r#"
/// @hook material3d
fn fs_material(in: NuxFrag3d) -> NuxMaterialOut {
    var mat = nux_pbr_default(in);
    mat.roughness = 0.25;
    return mat;
}
"#;
        assert_eq!(
            crate::detect_declarative_hook_kind(basic_pbr),
            Some(ShaderHookKind::Material3d)
        );
        let basic_browser = assemble_hook_browser_artifacts(
            basic_pbr,
            ShaderHookKind::Material3d,
            ShaderGeometryKind::Custom,
        )
        .expect("basic Material3D browser assembly succeeds");
        validate_compiled_or_publish_rstb(&basic_browser.web_gpu_rstb)
            .expect("basic Material3D WebGPU RSTB validates");

        let basic_pub = assemble_hook_publish_artifact(
            basic_pbr,
            ShaderHookKind::Material3d,
            ShaderGeometryKind::Custom,
        )
        .expect("basic Material3D 4-backend publish assembly succeeds");
        validate_compiled_or_publish_rstb(&basic_pub.rstb)
            .expect("basic Material3D publish RSTB validates");
        let basic_rstb = decode_rstb_container(&basic_pub.rstb).expect("RSTB decodes");
        assert_eq!(
            basic_rstb.variants.iter().map(|v| v.target).collect::<Vec<_>>(),
            expected_publish_targets
        );
        let basic_whole =
            decode_whole_module_source_container(&variant(&basic_rstb, TARGET_WGSL_SOURCE).blob)
                .expect("whole WGSL decodes");
        assert_eq!(
            basic_whole
                .entries
                .iter()
                .map(|e| (e.stage, e.logical.as_str()))
                .collect::<Vec<_>>(),
            vec![
                (0, "vs_main"),
                (0, "vs_main_instanced"),
                (0, "vs_main_deformed"),
                (1, "fs_main")
            ]
        );
        assert_eq!(basic_pub.interface.hook_kind, ShaderHookKind::Material3d);
        assert!(!basic_pub.interface.reads.uses_time);
        assert_eq!(
            basic_pub.interface.material_flags,
            Material3dFlags {
                has_vertex_hook: false,
                supports_instancing: true,
                reads_shadow: true,
                unlit: false,
                double_sided: false,
                alpha_mode: Material3dFlags::ALPHA_OPAQUE,
            }
        );

        // 2. Full featured Material3D: vs_material + Inputs + Group 1 texture + paired sampler + discard + nux.time.
        let dissolve_mat = r#"
/// @hook material3d alpha=mask double_sided
struct Inputs {
    /// default=0.0 range=0..1
    dissolve: f32,
    /// color default=#38bdf8
    edge_color: vec4<f32>,
}

@group(1) @binding(1) var noise_tex: texture_2d<f32>;

fn vs_material(v: NuxVert3d) -> NuxVert3d {
    var out = v;
    out.position.y += sin(v.position.x * 4.0 + nux.time * 3.0) * 0.05;
    return out;
}

fn fs_material(in: NuxFrag3d) -> NuxMaterialOut {
    let tex_n = textureSample(noise_tex, noise_tex_sampler, in.uv).r;
    let n = mix(nux_noise3d(in.world_pos * 3.5) * 0.5 + 0.5, tex_n, 0.5);
    if n < input.dissolve {
        discard;
    }
    var mat = nux_pbr_default(in);
    let edge = 1.0 - smoothstep(0.0, 0.08, n - input.dissolve);
    mat.emissive += input.edge_color.rgb * edge * 3.0;
    return mat;
}
"#;
        let dissolve_pub = assemble_hook_publish_artifact(
            dissolve_mat,
            ShaderHookKind::Material3d,
            ShaderGeometryKind::Custom,
        )
        .expect("dissolve Material3D 4-backend publish assembly succeeds");
        validate_compiled_or_publish_rstb(&dissolve_pub.rstb)
            .expect("dissolve Material3D publish RSTB validates");
        let dissolve_rstb = decode_rstb_container(&dissolve_pub.rstb).expect("RSTB decodes");
        let nxif_sec = dissolve_rstb
            .sections
            .iter()
            .find(|s| s.tag == SECTION_NUX_INTERFACE)
            .expect("NXIF section present");
        assert_eq!(nxif_sec.payload[4], NXIF_VERSION_V3);
        let decoded_iface = decode_shader_interface(&nxif_sec.payload).expect("NXIF v3 decodes");
        assert_eq!(decoded_iface, dissolve_pub.interface);
        assert!(decoded_iface.reads.uses_time);
        assert_eq!(decoded_iface.ubo_size, 32);
        assert_eq!(decoded_iface.fields.len(), 2);
        assert_eq!(decoded_iface.fields[0].name, "dissolve");
        assert_eq!(decoded_iface.fields[0].kind, UniformFieldKind::F32);
        assert_eq!(decoded_iface.fields[1].name, "edge_color");
        assert_eq!(decoded_iface.fields[1].kind, UniformFieldKind::Color);
        assert_eq!(decoded_iface.textures.len(), 1);
        assert_eq!(decoded_iface.textures[0].name, "noise_tex");
        assert_eq!(decoded_iface.textures[0].group, 1);
        assert_eq!(decoded_iface.textures[0].binding, 1);
        assert!(decoded_iface.textures[0].sampled);
        assert_eq!(
            decoded_iface.material_flags,
            Material3dFlags {
                has_vertex_hook: true,
                supports_instancing: true,
                reads_shadow: true,
                unlit: false,
                double_sided: true,
                alpha_mode: Material3dFlags::ALPHA_MASK,
            }
        );

        // 3. Unlit Material3D via nux_unlit + alpha=blend + double-sided + in.time read.
        let unlit_mat = r#"
/// @hook material3d alpha=blend double-sided
struct Inputs {
    /// default=0.8 range=0..1
    opacity: f32,
}

fn fs_material(in: NuxFrag3d) -> NuxMaterialOut {
    let pulse = 0.5 + 0.5 * sin(in.time * 2.0 + in.instance_custom.x);
    return nux_unlit(vec3<f32>(0.1, 0.8 * pulse, 1.0), input.opacity);
}
"#;
        let unlit_pub = assemble_hook_publish_artifact(
            unlit_mat,
            ShaderHookKind::Material3d,
            ShaderGeometryKind::Custom,
        )
        .expect("unlit Material3D 4-backend publish assembly succeeds");
        validate_compiled_or_publish_rstb(&unlit_pub.rstb)
            .expect("unlit Material3D publish RSTB validates");
        assert!(unlit_pub.interface.reads.uses_time);
        assert_eq!(
            unlit_pub.interface.material_flags,
            Material3dFlags {
                has_vertex_hook: false,
                supports_instancing: true,
                reads_shadow: false,
                unlit: true,
                double_sided: true,
                alpha_mode: Material3dFlags::ALPHA_BLEND,
            }
        );

        // 3b. Additive Material3D via @hook material3d alpha=add unlit double_sided.
        let add_mat = r#"
/// @hook material3d alpha=add unlit double_sided
fn fs_material(f: NuxFrag3d) -> NuxMaterialOut {
    return nux_unlit(vec3<f32>(1.0, 0.4, 0.8), 0.7);
}
"#;
        let add_assembled = assemble_hook_publish_artifact(
            add_mat,
            ShaderHookKind::Material3d,
            ShaderGeometryKind::Custom,
        )
        .expect("additive material3d should compile");
        assert_eq!(
            add_assembled.interface.material_flags,
            Material3dFlags {
                has_vertex_hook: false,
                supports_instancing: true,
                reads_shadow: false,
                unlit: true,
                double_sided: true,
                alpha_mode: Material3dFlags::ALPHA_ADD,
            }
        );

        // 4. Reject invalid Group 1 texture binding 5 (Material3D cap is 1..=4).
        let too_many_tex = r#"
/// @hook material3d
@group(1) @binding(5) var extra_tex: texture_2d<f32>;
@group(1) @binding(13) var extra_tex_sampler: sampler;
fn fs_material(in: NuxFrag3d) -> NuxMaterialOut {
    let c = textureSample(extra_tex, extra_tex_sampler, in.uv);
    return nux_unlit(c.rgb, c.a);
}
"#;
        assert!(
            reflect_hook_shader_interface(
                too_many_tex,
                ShaderHookKind::Material3d,
                ShaderGeometryKind::Custom,
            )
            .is_err(),
            "Material3D must reject Group 1 texture slot 5"
        );
    }

    #[test]
    #[ignore = "bakes third_party/nux/crates/nux-model3d/shaders/scene3d_{pbr,shadow}.wgsl into a staging directory"]
    fn bake_scene3d_builtin_rstbs() {
        use crate::shader::validate_compiled_or_publish_rstb;

        let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let shaders_dir =
            manifest_dir.join("../nux-model3d/shaders");
        let stage_dir = std::env::var_os("NUXIE_SCENE3D_SHADER_STAGE_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| manifest_dir.join("../../target/generated-scene3d-shaders"));
        std::fs::create_dir_all(&stage_dir)
            .unwrap_or_else(|e| panic!("failed to create staging dir {}: {e}", stage_dir.display()));
        for stem in ["scene3d_pbr", "scene3d_shadow"] {
            let wgsl_path = shaders_dir.join(format!("{stem}.wgsl"));
            let rstb_path = stage_dir.join(format!("{stem}.rstb"));
            let source = std::fs::read_to_string(&wgsl_path)
                .unwrap_or_else(|e| panic!("failed to read {}: {e}", wgsl_path.display()));
            let rstb = assemble_publish_shader_asset(&source)
                .unwrap_or_else(|e| panic!("{stem}.wgsl must compile cleanly for all 4 backends: {e}"));
            validate_compiled_or_publish_rstb(&rstb)
                .unwrap_or_else(|e| panic!("{stem} publish RSTB failed validation: {e}"));
            let decoded = decode_rstb_container(&rstb).expect("RSTB decodes");
            assert_eq!(
                decoded.variants.iter().map(|v| v.target).collect::<Vec<_>>(),
                vec![0, 16, 1, 11, 14, 15, 2, 10, 5, 13],
                "{stem} must contain all 4 backends + binding maps + GLSL fixups"
            );
            // Prepend the 1-byte unsigned ShaderAsset envelope (`0u8`) expected by `decode_shader_asset_bytes`.
            let mut enveloped = Vec::with_capacity(1 + rstb.len());
            enveloped.push(0u8);
            enveloped.extend_from_slice(&rstb);
            std::fs::write(&rstb_path, &enveloped)
                .unwrap_or_else(|e| panic!("failed to write {}: {e}", rstb_path.display()));
            let digest = Sha256::digest(&enveloped);
            let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
            let bytes_arr: Vec<String> = digest.iter().map(|b| format!("0x{b:02x}")).collect();
            println!(
                "BAKED {} ({} bytes) | sha256={hex} | [{}]",
                rstb_path.display(),
                enveloped.len(),
                bytes_arr.join(", ")
            );
        }
    }

    #[test]
    fn material3d_deformed_layout_contract_and_entry_isolation() {
        let sources = [
            (
                "lit_no_vs",
                r#"
/// @hook material3d
fn fs_material(f: NuxFrag3d) -> NuxMaterialOut {
    var mat = nux_pbr_default(f);
    mat.albedo = vec3<f32>(0.8, 0.3, 0.2);
    return mat;
}
"#,
            ),
            (
                "unlit_with_vs",
                r#"
/// @hook material3d unlit
fn vs_material(v: NuxVert3d) -> NuxVert3d {
    var out = v;
    out.position = v.position + v.normal * 0.02;
    return out;
}
fn fs_material(f: NuxFrag3d) -> NuxMaterialOut {
    return nux_unlit(f.world_normal * 0.5 + vec3<f32>(0.5), 1.0);
}
"#,
            ),
        ];

        for (label, src) in sources {
            let assembled = assemble_hook_publish_artifact(
                src,
                ShaderHookKind::Material3d,
                ShaderGeometryKind::Custom,
            )
            .unwrap_or_else(|e| panic!("{label} failed to assemble: {e}"));
            let decoded = decode_rstb_container(&assembled.rstb).expect("RSTB decodes");

            // Check Naga reflection of `NuxDeform3d` struct layout (7,184 bytes; offsets 0, 16, 1040).
            let assembled_wgsl = crate::shader::hooks::prepare_hook_wgsl(
                src,
                ShaderHookKind::Material3d,
                ShaderGeometryKind::Custom,
            )
            .expect("hook WGSL assembles");
            let module =
                naga::front::wgsl::parse_str(&assembled_wgsl.wgsl).expect("naga parses assembled wgsl");
            let deform_ty = module
                .types
                .iter()
                .find_map(|(_, ty)| {
                    (ty.name.as_deref() == Some("NuxDeform3d")).then_some(&ty.inner)
                })
                .expect("NuxDeform3d struct present in assembled Material3D");
            match deform_ty {
                naga::TypeInner::Struct { members, span } => {
                    assert_eq!(*span, 7184, "{label}: NuxDeform3d span must be 7184 bytes");
                    let offsets: Vec<u32> = members.iter().map(|m| m.offset).collect();
                    assert_eq!(offsets, vec![0, 16, 1040], "{label}: NuxDeform3d offsets");
                }
                other => panic!("{label}: expected struct for NuxDeform3d, got {other:?}"),
            }

            // Check per-entry binding isolation via ORE's `applyBindingMapFromDesc` +
            // `bindingMapForEntries`: `vs_main` and `vs_main_instanced` MUST NOT pull bindings
            // 13/14, while `vs_main_deformed` MUST declare both 13 (UBO) and 14 (morph texture).
            let bmap_var = decoded
                .variants
                .iter()
                .find(|v| v.target == 16)
                .expect("WGSL binding map variant");
            let entry_bindings_sec = decoded
                .sections
                .iter()
                .find(|s| s.tag == nux_ore_metal::rstb_entry_bindings::kRstbEntryBindingsTag)
                .expect("RSTB entry bindings section");
            let mut sm = nux_ore_metal::new_shader_module_backend_base();
            sm.applyBindingMapFromDesc(&nux_ore_metal::types::ShaderModuleDesc {
                bindingMapBytes: Some(&bmap_var.blob),
                bindingMapSize: bmap_var.blob.len() as u32,
                entryBindingBytes: Some(&entry_bindings_sec.payload),
                entryBindingSize: entry_bindings_sec.payload.len() as u32,
                ..Default::default()
            });
            for entry_name in ["vs_main", "vs_main_instanced"] {
                let filtered = nux_ore_metal::bind_group_layout::bindingMapForEntries(
                    Some(&sm),
                    Some(entry_name),
                    Some(&sm),
                    Some("fs_main"),
                );
                assert!(
                    !filtered.entries().iter().any(|e| e.group == 0 && (e.binding == 13 || e.binding == 14)),
                    "{label}: {entry_name} must NOT pull Group 0 deform bindings 13/14"
                );
            }
            let def_filtered = nux_ore_metal::bind_group_layout::bindingMapForEntries(
                Some(&sm),
                Some("vs_main_deformed"),
                Some(&sm),
                Some("fs_main"),
            );
            assert!(
                def_filtered.entries().iter().any(|e| e.group == 0 && e.binding == 13),
                "{label}: vs_main_deformed must declare Group 0 binding 13 (NuxDeform3d)"
            );
            assert!(
                def_filtered.entries().iter().any(|e| e.group == 0 && e.binding == 14),
                "{label}: vs_main_deformed must declare Group 0 binding 14 (nux_morph_tex)"
            );
        }
    }
}
