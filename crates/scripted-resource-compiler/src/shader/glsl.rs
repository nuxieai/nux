//! WebGL2 GLSL ES 3.00 projection for the shared RSTB v4 ShaderAsset.
//!
//! Naga stays in this trusted compiler crate. The browser runtime receives
//! per-entry GLSL, a target-11 binding map, target-14/15 link fixups, and the
//! tag-1 texture/sampler pairs required by Rive's exact ORE GL backend.

use std::collections::{BTreeMap, BTreeSet};

use naga::back::glsl;
use naga::proc::BoundsCheckPolicies;

use crate::shader::ShaderAssemblyError;
use crate::shader::reflect::{
    BindingMapEntry, ReflectedBinding, SLOT_ABSENT, STAGE_COMPUTE, STAGE_FRAGMENT, STAGE_VERTEX,
    resource_kind,
};
use crate::shader::rstb::PerEntrySource;

pub(crate) const TARGET_GLSL_SOURCE: u8 = 1;
pub(crate) const TARGET_GLSL_BINDING_MAP: u8 = 11;
pub(crate) const TARGET_GLSL_VERTEX_FIXUP: u8 = 14;
pub(crate) const TARGET_GLSL_FRAGMENT_FIXUP: u8 = 15;
pub(crate) const SECTION_TEXTURE_SAMPLER_PAIRS: u8 = 1;

const GL_FIXUP_VERSION: u8 = 1;
const GL_FIXUP_UBO_BLOCK: u8 = 0;
const GL_FIXUP_SAMPLER_UNIFORM: u8 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct TextureSamplerPair {
    pub texture_group: u8,
    pub texture_binding: u8,
    pub sampler_group: u8,
    pub sampler_binding: u8,
}

#[derive(Debug)]
pub(crate) struct WebGl2Assembly {
    pub entries: Vec<PerEntrySource>,
    pub binding_map: Vec<BindingMapEntry>,
    pub vertex_fixup: Vec<u8>,
    pub fragment_fixup: Vec<u8>,
    pub texture_sampler_pairs: Vec<TextureSamplerPair>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct GlFixup {
    kind: u8,
    slot: u8,
    name: String,
}

struct CompiledEntry {
    stage: naga::ShaderStage,
    logical: String,
    source: String,
    reflection: glsl::ReflectionInfo,
}

fn wire_binding(
    module: &naga::Module,
    handle: naga::Handle<naga::GlobalVariable>,
) -> Result<(u8, u8), ShaderAssemblyError> {
    let binding = module.global_variables[handle]
        .binding
        .ok_or_else(|| ShaderAssemblyError("Naga reflected an unbound GLSL resource".into()))?;
    Ok((
        u8::try_from(binding.group).map_err(|_| {
            ShaderAssemblyError(format!(
                "WGSL group {} exceeds the RSTB v4 u8 binding-map field",
                binding.group
            ))
        })?,
        u8::try_from(binding.binding).map_err(|_| {
            ShaderAssemblyError(format!(
                "WGSL binding {} exceeds the RSTB v4 u8 binding-map field",
                binding.binding
            ))
        })?,
    ))
}

fn stage_index(stage: naga::ShaderStage) -> Result<usize, ShaderAssemblyError> {
    match stage {
        naga::ShaderStage::Vertex => Ok(0),
        naga::ShaderStage::Fragment => Ok(1),
        naga::ShaderStage::Compute => Err(ShaderAssemblyError(
            "WebGL2 does not support compute shader entry points".into(),
        )),
        other => Err(ShaderAssemblyError(format!(
            "WebGL2 does not support {other:?} shader entry points"
        ))),
    }
}

fn encode_fixups(fixups: &BTreeSet<GlFixup>) -> Result<Vec<u8>, ShaderAssemblyError> {
    let count = u16::try_from(fixups.len())
        .map_err(|_| ShaderAssemblyError("GL fixup count exceeds u16".into()))?;
    let mut bytes = vec![GL_FIXUP_VERSION];
    bytes.extend_from_slice(&count.to_le_bytes());
    for fixup in fixups {
        let name_length = u16::try_from(fixup.name.len())
            .map_err(|_| ShaderAssemblyError("GL fixup name exceeds u16 bytes".into()))?;
        bytes.push(fixup.kind);
        bytes.push(fixup.slot);
        bytes.extend_from_slice(&name_length.to_le_bytes());
        bytes.extend_from_slice(fixup.name.as_bytes());
    }
    Ok(bytes)
}

pub(crate) fn encode_texture_sampler_pairs(
    pairs: &[TextureSamplerPair],
) -> Result<Vec<u8>, ShaderAssemblyError> {
    let count = u8::try_from(pairs.len())
        .map_err(|_| ShaderAssemblyError("texture/sampler pair count exceeds u8".into()))?;
    let mut bytes = Vec::with_capacity(1 + pairs.len() * 4);
    bytes.push(count);
    for pair in pairs {
        bytes.extend_from_slice(&[
            pair.texture_group,
            pair.texture_binding,
            pair.sampler_group,
            pair.sampler_binding,
        ]);
    }
    Ok(bytes)
}

fn allocate_gl_binding_map(
    reflected: &[ReflectedBinding],
    pairs: &[TextureSamplerPair],
) -> Result<Vec<BindingMapEntry>, ShaderAssemblyError> {
    if reflected
        .iter()
        .any(|binding| binding.stage_mask & STAGE_COMPUTE != 0)
    {
        return Err(ShaderAssemblyError(
            "WebGL2 does not support compute-visible shader resources".into(),
        ));
    }
    if let Some(binding) = reflected.iter().find(|binding| {
        matches!(
            binding.kind,
            resource_kind::STORAGE_BUFFER_RO
                | resource_kind::STORAGE_BUFFER_RW
                | resource_kind::STORAGE_TEXTURE
        )
    }) {
        return Err(ShaderAssemblyError(format!(
            "WebGL2 does not support storage resource at group {} binding {}",
            binding.group, binding.binding
        )));
    }

    let mut texture_slots = BTreeMap::new();
    let mut next_texture_slot = 0u16;
    for binding in reflected
        .iter()
        .filter(|binding| binding.kind == resource_kind::SAMPLED_TEXTURE)
    {
        texture_slots.insert((binding.group, binding.binding), next_texture_slot);
        next_texture_slot = next_texture_slot
            .checked_add(1)
            .ok_or_else(|| ShaderAssemblyError("GL texture slot allocation overflowed".into()))?;
    }

    let mut sampler_slots = BTreeMap::new();
    for pair in pairs {
        let texture_slot = *texture_slots
            .get(&(pair.texture_group, pair.texture_binding))
            .ok_or_else(|| {
                ShaderAssemblyError("GL texture/sampler pair names an absent texture".into())
            })?;
        match sampler_slots.insert((pair.sampler_group, pair.sampler_binding), texture_slot) {
            Some(existing) if existing != texture_slot => {
                return Err(ShaderAssemblyError(format!(
                    "WebGL2 cannot bind sampler group {} binding {} to multiple textures",
                    pair.sampler_group, pair.sampler_binding
                )));
            }
            _ => {}
        }
    }

    let mut next_buffer_slot = 0u16;
    reflected
        .iter()
        .map(|binding| {
            let slot = match binding.kind {
                resource_kind::UNIFORM_BUFFER => {
                    let slot = next_buffer_slot;
                    next_buffer_slot = next_buffer_slot.checked_add(1).ok_or_else(|| {
                        ShaderAssemblyError("GL uniform slot allocation overflowed".into())
                    })?;
                    slot
                }
                resource_kind::SAMPLED_TEXTURE => *texture_slots
                    .get(&(binding.group, binding.binding))
                    .expect("sampled textures were allocated above"),
                resource_kind::SAMPLER | resource_kind::COMPARISON_SAMPLER => *sampler_slots
                    .get(&(binding.group, binding.binding))
                    .ok_or_else(|| {
                        ShaderAssemblyError(format!(
                            "WebGL2 sampler at group {} binding {} is not paired with a sampled texture",
                            binding.group, binding.binding
                        ))
                    })?,
                _ => unreachable!("storage resources were rejected above"),
            };
            if slot > u8::MAX.into() {
                return Err(ShaderAssemblyError(
                    "GL native resource slot exceeds the RSTB fixup u8 field".into(),
                ));
            }
            let mut backend_slot = [SLOT_ABSENT; 3];
            if binding.stage_mask & STAGE_VERTEX != 0 {
                backend_slot[0] = slot;
            }
            if binding.stage_mask & STAGE_FRAGMENT != 0 {
                backend_slot[1] = slot;
            }
            Ok(BindingMapEntry {
                group: binding.group,
                binding: binding.binding,
                kind: binding.kind,
                stage_mask: binding.stage_mask,
                backend_space: 0,
                backend_slot,
                tex_view_dim: binding.tex_view_dim,
                tex_sample_type: binding.tex_sample_type,
                multisampled: binding.multisampled,
            })
        })
        .collect()
}

pub(crate) fn assemble_webgl2(
    module: &naga::Module,
    info: &naga::valid::ModuleInfo,
    reflected: &[ReflectedBinding],
) -> Result<WebGl2Assembly, ShaderAssemblyError> {
    let options = glsl::Options {
        version: glsl::Version::new_gles(300),
        writer_flags: glsl::WriterFlags::ADJUST_COORDINATE_SPACE,
        binding_map: glsl::BindingMap::default(),
        zero_initialize_workgroup_memory: true,
    };
    let mut compiled = Vec::with_capacity(module.entry_points.len());
    let mut pairs = BTreeSet::new();
    for entry in &module.entry_points {
        stage_index(entry.stage)?;
        let mut source = String::new();
        let reflection = glsl::Writer::new(
            &mut source,
            module,
            info,
            &options,
            &glsl::PipelineOptions {
                shader_stage: entry.stage,
                entry_point: entry.name.clone(),
                multiview: None,
            },
            BoundsCheckPolicies::default(),
        )
        .map_err(|error| ShaderAssemblyError(format!("GLSL setup: {error}")))?
        .write()
        .map_err(|error| ShaderAssemblyError(format!("GLSL write: {error}")))?;

        for mapping in reflection.texture_mapping.values() {
            let Some(sampler) = mapping.sampler else {
                continue;
            };
            let (texture_group, texture_binding) = wire_binding(module, mapping.texture)?;
            let (sampler_group, sampler_binding) = wire_binding(module, sampler)?;
            pairs.insert(TextureSamplerPair {
                texture_group,
                texture_binding,
                sampler_group,
                sampler_binding,
            });
        }
        compiled.push(CompiledEntry {
            stage: entry.stage,
            logical: entry.name.clone(),
            source,
            reflection,
        });
    }

    let pairs = pairs.into_iter().collect::<Vec<_>>();
    let binding_map = allocate_gl_binding_map(reflected, &pairs)?;
    let binding_rows = binding_map
        .iter()
        .map(|binding| ((binding.group, binding.binding), binding))
        .collect::<BTreeMap<_, _>>();
    let mut vertex_fixups = BTreeSet::new();
    let mut fragment_fixups = BTreeSet::new();
    let mut entries = Vec::with_capacity(compiled.len());
    for compiled in compiled {
        let stage = stage_index(compiled.stage)?;
        let destination = if stage == 0 {
            &mut vertex_fixups
        } else {
            &mut fragment_fixups
        };
        for (handle, name) in &compiled.reflection.uniforms {
            let identity = wire_binding(module, *handle)?;
            let binding = binding_rows.get(&identity).ok_or_else(|| {
                ShaderAssemblyError("GLSL reflected a uniform absent from the binding map".into())
            })?;
            if binding.kind != resource_kind::UNIFORM_BUFFER {
                return Err(ShaderAssemblyError(
                    "WebGL2 only supports uniform-buffer GLSL block fixups".into(),
                ));
            }
            let slot = binding.backend_slot[stage];
            if slot == SLOT_ABSENT {
                return Err(ShaderAssemblyError(
                    "GLSL reflected a uniform absent from its stage binding map".into(),
                ));
            }
            destination.insert(GlFixup {
                kind: GL_FIXUP_UBO_BLOCK,
                slot: slot as u8,
                name: name.clone(),
            });
        }
        for (name, mapping) in &compiled.reflection.texture_mapping {
            let identity = wire_binding(module, mapping.texture)?;
            let binding = binding_rows.get(&identity).ok_or_else(|| {
                ShaderAssemblyError("GLSL reflected a texture absent from the binding map".into())
            })?;
            let slot = binding.backend_slot[stage];
            if slot == SLOT_ABSENT {
                return Err(ShaderAssemblyError(
                    "GLSL reflected a texture absent from its stage binding map".into(),
                ));
            }
            destination.insert(GlFixup {
                kind: GL_FIXUP_SAMPLER_UNIFORM,
                slot: slot as u8,
                name: name.clone(),
            });
        }
        entries.push(PerEntrySource {
            stage: stage as u8,
            logical: compiled.logical,
            physical: "main".into(),
            source: compiled.source.into_bytes(),
        });
    }

    Ok(WebGl2Assembly {
        entries,
        binding_map,
        vertex_fixup: encode_fixups(&vertex_fixups)?,
        fragment_fixup: encode_fixups(&fragment_fixups)?,
        texture_sampler_pairs: pairs,
    })
}

#[cfg(test)]
mod tests {
    use naga::valid::{Capabilities, ValidationFlags, Validator};

    use super::*;
    use crate::shader::reflect::reflect_validated_bindings;

    fn compile(source: &str) -> Result<WebGl2Assembly, ShaderAssemblyError> {
        let module = naga::front::wgsl::parse_str(source)
            .map_err(|error| ShaderAssemblyError(error.emit_to_string(source)))?;
        let info = Validator::new(ValidationFlags::all(), Capabilities::all())
            .validate(&module)
            .map_err(|error| ShaderAssemblyError(error.emit_to_string(source)))?;
        let reflected = reflect_validated_bindings(&module, &info)?;
        assemble_webgl2(&module, &info, &reflected)
    }

    #[test]
    fn emits_one_gles_300_module_per_graphics_entry() {
        let assembly = compile(
            r#"
@vertex fn custom_vertex() -> @builtin(position) vec4<f32> { return vec4<f32>(0.0); }
@fragment fn custom_fragment() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }
"#,
        )
        .expect("portable shader compiles");
        assert_eq!(assembly.entries.len(), 2);
        assert_eq!(assembly.entries[0].logical, "custom_vertex");
        assert_eq!(assembly.entries[0].physical, "main");
        assert!(assembly.entries[0].source.starts_with(b"#version 300 es"));
        assert_eq!(assembly.entries[1].logical, "custom_fragment");
        assert_eq!(assembly.entries[1].physical, "main");
    }

    #[test]
    fn pairs_combined_glsl_sampler_with_one_shared_texture_unit() {
        let assembly = compile(
            r#"
@group(2) @binding(4) var image: texture_2d<f32>;
@group(2) @binding(7) var image_sampler: sampler;
@vertex fn vs_main() -> @builtin(position) vec4<f32> { return vec4<f32>(0.0); }
@fragment fn fs_main() -> @location(0) vec4<f32> {
    return textureSample(image, image_sampler, vec2<f32>(0.5));
}
"#,
        )
        .expect("textured shader compiles");
        assert_eq!(
            assembly.texture_sampler_pairs,
            vec![TextureSamplerPair {
                texture_group: 2,
                texture_binding: 4,
                sampler_group: 2,
                sampler_binding: 7,
            }],
        );
        let texture = assembly
            .binding_map
            .iter()
            .find(|entry| entry.binding == 4)
            .expect("texture row");
        let sampler = assembly
            .binding_map
            .iter()
            .find(|entry| entry.binding == 7)
            .expect("sampler row");
        assert_eq!(texture.backend_slot[1], sampler.backend_slot[1]);
        assert_ne!(texture.backend_slot[1], SLOT_ABSENT);
        assert!(assembly.fragment_fixup.len() > 3);
    }

    #[test]
    fn rejects_compute_entries_in_the_shared_interactive_artifact() {
        let error = compile("@compute @workgroup_size(1) fn compute_main() {}")
            .expect_err("WebGL2 fallback cannot consume compute");
        assert!(
            error
                .to_string()
                .contains("WebGL2 does not support compute")
        );
    }
}
