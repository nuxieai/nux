//! Trusted WGSL-to-SPIR-V assembly for published Vulkan artifacts.
//!
//! Rive's Vulkan backend consumes one whole-module SPIR-V target (`5`) and a
//! paired binding-map sidecar (`13`). Sparse authored bindings are compacted
//! independently inside each bind group. The same allocation drives both
//! Naga's SPIR-V decorations and Rive's binding-map rows so they cannot drift.

use naga::back::spv;

use crate::shader::ShaderAssemblyError;
use crate::shader::reflect::{
    BindingMapEntry, ReflectedBinding, SLOT_ABSENT, STAGE_COMPUTE, STAGE_FRAGMENT, STAGE_VERTEX,
    encode_binding_map_blob,
};
use crate::shader::rstb::{
    MAX_SHADER_MODULE_BYTES, WholeModuleEntry, encode_whole_module_source_container,
};

pub(crate) const TARGET_VULKAN_SPIRV_SOURCE: u8 = 5;
pub(crate) const TARGET_VULKAN_SPIRV_BINDING_MAP: u8 = 13;

const MAX_BIND_GROUPS: u8 = 4;
const MAX_BINDINGS_PER_GROUP: u16 = 16;

#[derive(Debug)]
pub(crate) struct VulkanAssembly {
    pub source_container: Vec<u8>,
    pub binding_map: Vec<u8>,
}

fn stage_wire(stage: naga::ShaderStage) -> Result<u8, ShaderAssemblyError> {
    match stage {
        naga::ShaderStage::Vertex => Ok(0),
        naga::ShaderStage::Fragment => Ok(1),
        naga::ShaderStage::Compute => Ok(2),
        other => Err(ShaderAssemblyError(format!(
            "Vulkan does not support {other:?} shader entry points"
        ))),
    }
}

fn allocate_bindings(
    reflected: &[ReflectedBinding],
) -> Result<(Vec<BindingMapEntry>, spv::BindingMap), ShaderAssemblyError> {
    let mut ordered = reflected.iter().collect::<Vec<_>>();
    ordered.sort_by_key(|binding| (binding.group, binding.binding));

    let mut next_slot = [0u16; MAX_BIND_GROUPS as usize];
    let mut rows = Vec::with_capacity(ordered.len());
    let mut naga_bindings = spv::BindingMap::default();

    for binding in ordered {
        if binding.group >= MAX_BIND_GROUPS {
            return Err(ShaderAssemblyError(format!(
                "Vulkan GPU canvas group {} exceeds ORE's four bind groups",
                binding.group
            )));
        }
        let slot = next_slot[binding.group as usize];
        if slot >= MAX_BINDINGS_PER_GROUP {
            return Err(ShaderAssemblyError(format!(
                "Vulkan GPU canvas group {} exceeds ORE's {MAX_BINDINGS_PER_GROUP} bindings per group",
                binding.group
            )));
        }
        next_slot[binding.group as usize] = slot + 1;

        let resource = naga::ResourceBinding {
            group: u32::from(binding.group),
            binding: u32::from(binding.binding),
        };
        if naga_bindings
            .insert(
                resource,
                spv::BindingInfo {
                    descriptor_set: u32::from(binding.group),
                    binding: u32::from(slot),
                    binding_array_size: None,
                },
            )
            .is_some()
        {
            return Err(ShaderAssemblyError(format!(
                "WGSL declares duplicate resource group {} binding {}",
                binding.group, binding.binding
            )));
        }

        let mut backend_slot = [SLOT_ABSENT; 3];
        for (stage, stage_bit) in [STAGE_VERTEX, STAGE_FRAGMENT, STAGE_COMPUTE]
            .into_iter()
            .enumerate()
        {
            if binding.stage_mask & stage_bit != 0 {
                backend_slot[stage] = slot;
            }
        }
        rows.push(BindingMapEntry {
            group: binding.group,
            binding: binding.binding,
            kind: binding.kind,
            stage_mask: binding.stage_mask,
            backend_space: binding.group,
            backend_slot,
            tex_view_dim: binding.tex_view_dim,
            tex_sample_type: binding.tex_sample_type,
            multisampled: binding.multisampled,
        });
    }

    Ok((rows, naga_bindings))
}

pub(crate) fn assemble_vulkan(
    module: &naga::Module,
    info: &naga::valid::ModuleInfo,
    reflected: &[ReflectedBinding],
) -> Result<VulkanAssembly, ShaderAssemblyError> {
    let entries = module
        .entry_points
        .iter()
        .map(|entry| {
            Ok(WholeModuleEntry {
                stage: stage_wire(entry.stage)?,
                logical: entry.name.clone(),
                physical: entry.name.clone(),
            })
        })
        .collect::<Result<Vec<_>, ShaderAssemblyError>>()?;
    let (rows, naga_bindings) = allocate_bindings(reflected)?;
    let options = spv::Options {
        lang_version: (1, 0),
        flags: spv::WriterFlags::ADJUST_COORDINATE_SPACE,
        fake_missing_bindings: false,
        binding_map: naga_bindings,
        debug_info: None,
        ..spv::Options::default()
    };
    // `None` deliberately emits every entry point into one shared module.
    let words = spv::write_vec(module, info, &options, None)
        .map_err(|error| ShaderAssemblyError(format!("Vulkan SPIR-V write: {error}")))?;
    let mut source = Vec::with_capacity(words.len() * std::mem::size_of::<u32>());
    for word in words {
        source.extend_from_slice(&word.to_le_bytes());
    }
    if source.is_empty() || source.len() > MAX_SHADER_MODULE_BYTES {
        return Err(ShaderAssemblyError(format!(
            "Vulkan SPIR-V module size must be between 1 and {MAX_SHADER_MODULE_BYTES} bytes"
        )));
    }
    let source_container = encode_whole_module_source_container(&entries, &source)
        .ok_or_else(|| ShaderAssemblyError("Vulkan SPIR-V exceeds RSTB v4 wire limits".into()))?;

    Ok(VulkanAssembly {
        source_container,
        binding_map: encode_binding_map_blob(&rows),
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use naga::valid::{Capabilities, ValidationFlags, Validator};

    use super::*;
    use crate::shader::reflect::{
        SLOT_ABSENT, STAGE_FRAGMENT, STAGE_VERTEX, decode_binding_map_blob,
        reflect_validated_bindings,
    };
    use crate::shader::rstb::decode_whole_module_source_container;

    fn compile(source: &str) -> VulkanAssembly {
        let module = naga::front::wgsl::parse_str(source).expect("WGSL parses");
        let info = Validator::new(ValidationFlags::all(), Capabilities::all())
            .validate(&module)
            .expect("WGSL validates");
        let reflected = reflect_validated_bindings(&module, &info).expect("bindings reflect");
        assemble_vulkan(&module, &info, &reflected).expect("Vulkan assembly succeeds")
    }

    #[derive(Debug, PartialEq, Eq)]
    struct SpirvProbe {
        descriptor_slots: Vec<(u32, u32)>,
        saw_position_y_negate: bool,
        saw_op_name: bool,
    }

    fn probe_spirv(bytes: &[u8]) -> Option<SpirvProbe> {
        const MAX_BYTES: usize = 1024 * 1024;
        const MAGIC: u32 = 0x0723_0203;
        const VERSION_1_0: u32 = 0x0001_0000;
        const OP_NAME: u16 = 5;
        const OP_DECORATE: u16 = 71;
        const OP_FNEGATE: u16 = 127;
        const DEC_BINDING: u32 = 33;
        const DEC_DESCRIPTOR_SET: u32 = 34;

        if bytes.len() < 5 * 4 || bytes.len() > MAX_BYTES || bytes.len() % 4 != 0 {
            return None;
        }
        let words = bytes
            .chunks_exact(4)
            .map(|bytes| u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
            .collect::<Vec<_>>();
        if words[0] != MAGIC || words[1] != VERSION_1_0 || words[4] != 0 {
            return None;
        }

        let mut by_id = BTreeMap::<u32, (Option<u32>, Option<u32>)>::new();
        let mut cursor = 5usize;
        let mut saw_position_y_negate = false;
        let mut saw_op_name = false;
        while cursor < words.len() {
            let header = words[cursor];
            let word_count = (header >> 16) as usize;
            let opcode = (header & 0xffff) as u16;
            if word_count == 0 {
                return None;
            }
            let end = cursor
                .checked_add(word_count)
                .filter(|end| *end <= words.len())?;
            saw_position_y_negate |= opcode == OP_FNEGATE;
            saw_op_name |= opcode == OP_NAME;
            if opcode == OP_DECORATE {
                if word_count < 3 {
                    return None;
                }
                let id = words[cursor + 1];
                let decoration = words[cursor + 2];
                if decoration == DEC_BINDING || decoration == DEC_DESCRIPTOR_SET {
                    if word_count != 4 {
                        return None;
                    }
                    let pair = by_id.entry(id).or_default();
                    let field = if decoration == DEC_DESCRIPTOR_SET {
                        &mut pair.0
                    } else {
                        &mut pair.1
                    };
                    if field.replace(words[cursor + 3]).is_some() {
                        return None;
                    }
                }
            }
            cursor = end;
        }

        let mut descriptor_slots = Vec::with_capacity(by_id.len());
        for (_, (set, binding)) in by_id {
            descriptor_slots.push((set?, binding?));
        }
        descriptor_slots.sort_unstable();
        Some(SpirvProbe {
            descriptor_slots,
            saw_position_y_negate,
            saw_op_name,
        })
    }

    #[test]
    fn sparse_bindings_compact_per_group_and_preserve_stage_visibility() {
        const WGSL: &str = r#"
struct Data { value: vec4<f32> }
@group(0) @binding(0) var<uniform> vertex_data: Data;
@group(0) @binding(7) var<uniform> fragment_data: Data;
@group(1) @binding(7) var<uniform> shared_data: Data;

@vertex
fn custom_vertex() -> @builtin(position) vec4<f32> {
    return vertex_data.value + vec4<f32>(shared_data.value.xy, 0.0, 0.0);
}

@fragment
fn custom_fragment() -> @location(0) vec4<f32> {
    return fragment_data.value + shared_data.value;
}
"#;
        let assembly = compile(WGSL);
        let rows = decode_binding_map_blob(&assembly.binding_map).expect("target 13 decodes");
        assert_eq!(rows.len(), 3);

        assert_eq!((rows[0].group, rows[0].binding), (0, 0));
        assert_eq!(rows[0].stage_mask, STAGE_VERTEX);
        assert_eq!(rows[0].backend_slot, [0, SLOT_ABSENT, SLOT_ABSENT]);

        assert_eq!((rows[1].group, rows[1].binding), (0, 7));
        assert_eq!(rows[1].stage_mask, STAGE_FRAGMENT);
        assert_eq!(rows[1].backend_slot, [SLOT_ABSENT, 1, SLOT_ABSENT]);

        assert_eq!((rows[2].group, rows[2].binding), (1, 7));
        assert_eq!(rows[2].stage_mask, STAGE_VERTEX | STAGE_FRAGMENT);
        assert_eq!(rows[2].backend_slot, [0, 0, SLOT_ABSENT]);

        let whole = decode_whole_module_source_container(&assembly.source_container)
            .expect("target 5 whole module decodes");
        let probe = probe_spirv(&whole.source).expect("target 5 SPIR-V is structurally bounded");
        assert_eq!(
            probe.descriptor_slots,
            vec![(0, 0), (0, 1), (1, 0)],
            "target 5 decorations must use the exact same compact slots as target 13",
        );
    }

    #[test]
    fn spirv_is_one_deterministic_version_1_module_with_authored_entry_names() {
        const WGSL: &str = r#"
@vertex
fn authored_vertex() -> @builtin(position) vec4<f32> {
    return vec4<f32>(0.0, 0.0, 0.0, 1.0);
}

@fragment
fn authored_fragment() -> @location(0) vec4<f32> {
    return vec4<f32>(1.0, 0.0, 0.0, 1.0);
}
"#;
        let first = compile(WGSL);
        let second = compile(WGSL);
        assert_eq!(first.source_container, second.source_container);
        assert_eq!(first.binding_map, second.binding_map);

        let whole = decode_whole_module_source_container(&first.source_container)
            .expect("target 5 whole module decodes");
        assert_eq!(
            whole
                .entries
                .iter()
                .map(|entry| (entry.stage, entry.logical.as_str(), entry.physical.as_str()))
                .collect::<Vec<_>>(),
            vec![
                (0, "authored_vertex", "authored_vertex"),
                (1, "authored_fragment", "authored_fragment"),
            ],
        );
        assert_eq!(whole.source.len() % std::mem::size_of::<u32>(), 0);
        assert_eq!(&whole.source[..4], &[0x03, 0x02, 0x23, 0x07]);
        assert_eq!(&whole.source[4..8], &[0x00, 0x00, 0x01, 0x00]);
        let probe = probe_spirv(&whole.source).expect("target 5 SPIR-V is structurally bounded");
        assert!(probe.saw_position_y_negate);
        assert!(!probe.saw_op_name, "debug and varying labels stay disabled");
    }
}
