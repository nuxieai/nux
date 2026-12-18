//! Trusted WGSL-to-MSL assembly for published Apple artifacts, and for the
//! editor's own shaders.
//!
//! Naga remains a server-side editor dependency. The runtime receives only
//! target-2 MSL, target-10 native bindings, and digest-bound supplemental
//! reflection. This compiler emits only what ORE's Metal bind groups carry:
//! non-array uniform buffers, sampled textures and samplers, each kind in its
//! own slots, in groups 0-3, with user buffer slots 0-29. A published shader
//! and one of the editor's own bind the same way.

use std::collections::{BTreeMap, BTreeSet};

use naga::back::msl;
use naga::proc::{BoundsCheckPolicies, Layouter};
use sha2::{Digest as _, Sha256};

use crate::shader::ShaderAssemblyError;
use crate::shader::reflect::{
    BindingMapEntry, ReflectedBinding, SLOT_ABSENT, STAGE_COMPUTE, STAGE_FRAGMENT, STAGE_VERTEX,
    encode_binding_map_blob, resource_kind,
};
use crate::shader::rstb::{WholeModuleEntry, encode_whole_module_source_container};

pub(crate) const TARGET_METAL_SOURCE: u8 = 2;
pub(crate) const TARGET_METAL_BINDING_MAP: u8 = 10;
pub(crate) const SECTION_SUPPLEMENTAL_REFLECTION: u8 = 128;

const SUPPLEMENTAL_REFLECTION_VERSION: u8 = 1;
const MAX_SHADER_MODULE_BYTES: usize = 1024 * 1024;
const MAX_BIND_GROUPS: u8 = 4;
// Metal exposes 31 buffer slots. ORE reserves [[buffer(30)]] for future
// immediate/sizes data, so authored resources may use only 0..=29.
const MAX_USER_BUFFER_SLOT: u16 = 29;
// iOS Metal exposes 31 texture slots and 16 sampler slots per stage.
const MAX_TEXTURE_SLOT: u16 = 30;
const MAX_SAMPLER_SLOT: u16 = 15;

/// The Metal slots a kind of resource takes: buffers, textures or samplers,
/// each counted on its own in each stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SlotSpace {
    Buffer,
    Texture,
    Sampler,
}

impl SlotSpace {
    fn of(kind: u8) -> Option<Self> {
        match kind {
            resource_kind::UNIFORM_BUFFER => Some(Self::Buffer),
            resource_kind::SAMPLED_TEXTURE => Some(Self::Texture),
            resource_kind::SAMPLER | resource_kind::COMPARISON_SAMPLER => Some(Self::Sampler),
            _ => None,
        }
    }

    fn index(self) -> usize {
        self as usize
    }

    fn max_slot(self) -> u16 {
        match self {
            Self::Buffer => MAX_USER_BUFFER_SLOT,
            Self::Texture => MAX_TEXTURE_SLOT,
            Self::Sampler => MAX_SAMPLER_SLOT,
        }
    }
}

#[derive(Debug)]
pub(crate) struct MetalAssembly {
    pub source_container: Vec<u8>,
    pub binding_map: Vec<u8>,
    pub supplemental_reflection: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct InterfaceVariable {
    binding_kind: u8,
    binding_value: u16,
    interface_type: u8,
    interpolation: u8,
    sampling: u8,
}

fn stage_index(stage: naga::ShaderStage) -> Result<usize, ShaderAssemblyError> {
    match stage {
        naga::ShaderStage::Vertex => Ok(0),
        naga::ShaderStage::Fragment => Ok(1),
        naga::ShaderStage::Compute => Ok(2),
        other => Err(ShaderAssemblyError(format!(
            "Apple Metal does not support {other:?} shader entry points"
        ))),
    }
}

fn stage_wire(stage: naga::ShaderStage) -> Result<u8, ShaderAssemblyError> {
    Ok(stage_index(stage)? as u8)
}

/// What an author calls a kind of resource a shader cannot read on Apple
/// platforms.
fn unreadable_resource_word(kind: u8) -> &'static str {
    match kind {
        resource_kind::STORAGE_TEXTURE => "storage texture",
        _ => "storage buffer",
    }
}

/// A shader reads uniform buffers, textures and samplers on Apple platforms.
/// Refuse one that declares a storage texture or a storage buffer, naming
/// each such declaration as the author wrote it and saying what to write
/// instead.
fn refuse_unreadable_resources(
    module: &naga::Module,
    reflected: &[ReflectedBinding],
) -> Result<(), ShaderAssemblyError> {
    let declared = reflected
        .iter()
        .filter(|binding| SlotSpace::of(binding.kind).is_none())
        .map(|binding| {
            let name = module
                .global_variables
                .iter()
                .find(|(_, global)| {
                    global.binding.as_ref().is_some_and(|at| {
                        at.group == u32::from(binding.group)
                            && at.binding == u32::from(binding.binding)
                    })
                })
                .and_then(|(_, global)| global.name.as_deref())
                .unwrap_or("unnamed");
            format!(
                "the {} `{name}` (@group({}) @binding({}))",
                unreadable_resource_word(binding.kind),
                binding.group,
                binding.binding
            )
        })
        .collect::<Vec<_>>();
    if declared.is_empty() {
        return Ok(());
    }
    Err(ShaderAssemblyError(format!(
        "Apple platforms cannot draw this shader: it declares {}, and a shader reads only uniform buffers, textures and samplers there. \
         Pass values in a `var<uniform>` and pictures in a texture with a sampler, \
         and keep anything carried from one frame to the next in a texture the script draws into",
        declared.join(", ")
    )))
}

fn allocate_binding_map(reflected: &[ReflectedBinding]) -> Result<Vec<BindingMapEntry>, ShaderAssemblyError> {
    // The next free slot of each slot space, in each stage.
    let mut next_slot = [[0u16; 3]; 3];
    reflected
        .iter()
        .map(|binding| {
            let Some(space) = SlotSpace::of(binding.kind) else {
                // `refuse_unreadable_resources` names these to the author first.
                return Err(ShaderAssemblyError(format!(
                    "Apple Metal shaders bind uniform buffers, sampled textures and samplers; group {} binding {} has resource kind {}",
                    binding.group, binding.binding, binding.kind
                )));
            };
            if binding.group >= MAX_BIND_GROUPS {
                return Err(ShaderAssemblyError(format!(
                    "Apple Metal GPU canvas group {} exceeds ORE's four bind groups",
                    binding.group
                )));
            }
            if binding.stage_mask == 0 {
                return Err(ShaderAssemblyError(format!(
                    "Apple Metal GPU canvas binding group {} binding {} is unused by every entry point",
                    binding.group, binding.binding
                )));
            }

            let mut backend_slot = [SLOT_ABSENT; 3];
            for (stage, stage_bit) in [STAGE_VERTEX, STAGE_FRAGMENT, STAGE_COMPUTE]
                .into_iter()
                .enumerate()
            {
                if binding.stage_mask & stage_bit == 0 {
                    continue;
                }
                let slot = next_slot[space.index()][stage];
                if slot > space.max_slot() {
                    let (things, instead) = match space {
                        SlotSpace::Buffer => ("uniform buffers", "Put values that go together in one `var<uniform>` struct"),
                        SlotSpace::Texture => ("textures", "Read fewer textures in one shader, or pack several pictures into one"),
                        SlotSpace::Sampler => ("samplers", "Read several textures through one sampler"),
                    };
                    return Err(ShaderAssemblyError(format!(
                        "Apple platforms cannot draw this shader: its {} stage reads more than {} {things}. {instead}",
                        ["vertex", "fragment", "compute"][stage],
                        space.max_slot() + 1
                    )));
                }
                backend_slot[stage] = slot;
                next_slot[space.index()][stage] = slot + 1;
            }

            Ok(BindingMapEntry {
                group: binding.group,
                binding: binding.binding,
                kind: binding.kind,
                stage_mask: binding.stage_mask,
                backend_space: binding.group,
                backend_slot,
                tex_view_dim: binding.tex_view_dim,
                tex_sample_type: binding.tex_sample_type,
                multisampled: binding.multisampled,
            })
        })
        .collect()
}

fn wire_binding(binding: naga::ResourceBinding) -> Result<(u8, u8), ShaderAssemblyError> {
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

fn validate_native_binding_shapes(
    module: &naga::Module,
    rows: &[BindingMapEntry],
) -> Result<(), ShaderAssemblyError> {
    let expected = rows
        .iter()
        .map(|row| ((row.group, row.binding), row))
        .collect::<BTreeMap<_, _>>();
    let mut seen = BTreeSet::new();
    for (_, global) in module.global_variables.iter() {
        let Some(resource_binding) = global.binding else {
            continue;
        };
        let identity = wire_binding(resource_binding)?;
        if !seen.insert(identity) {
            return Err(ShaderAssemblyError(format!(
                "WGSL declares duplicate resource group {} binding {}",
                identity.0, identity.1
            )));
        }
        if !expected.contains_key(&identity) {
            return Err(ShaderAssemblyError(format!(
                "Apple Metal binding group {} binding {} is absent from reflection",
                identity.0, identity.1
            )));
        }
        if matches!(
            module.types[global.ty].inner,
            naga::TypeInner::BindingArray { .. }
        ) {
            return Err(ShaderAssemblyError(format!(
                "Apple Metal GPU canvas binding arrays are deferred; group {} binding {} is an array",
                identity.0, identity.1
            )));
        }
    }
    if seen.len() != expected.len() {
        return Err(ShaderAssemblyError(
            "Apple Metal reflected a resource absent from the WGSL module".into(),
        ));
    }
    Ok(())
}

fn entry_point_resource_map(
    module: &naga::Module,
    info: &naga::valid::ModuleInfo,
    rows: &[BindingMapEntry],
) -> Result<msl::EntryPointResourceMap, ShaderAssemblyError> {
    let rows = rows
        .iter()
        .map(|row| ((row.group, row.binding), row))
        .collect::<BTreeMap<_, _>>();
    let mut result = msl::EntryPointResourceMap::new();
    for (entry_index, entry) in module.entry_points.iter().enumerate() {
        let stage = stage_index(entry.stage)?;
        let function_info = info.get_entry_point(entry_index);
        let mut resources = msl::EntryPointResources::default();
        for (handle, global) in module.global_variables.iter() {
            let Some(resource_binding) = global.binding else {
                continue;
            };
            if function_info[handle].is_empty() {
                continue;
            }
            let identity = wire_binding(resource_binding)?;
            let row = rows.get(&identity).ok_or_else(|| {
                ShaderAssemblyError(format!(
                    "Apple Metal entry '{}' uses unreflected group {} binding {}",
                    entry.name, identity.0, identity.1
                ))
            })?;
            let slot = row.backend_slot[stage];
            if slot == SLOT_ABSENT {
                return Err(ShaderAssemblyError(format!(
                    "Apple Metal entry '{}' uses group {} binding {} without a native slot",
                    entry.name, identity.0, identity.1
                )));
            }
            let slot = u8::try_from(slot)
                .map_err(|_| ShaderAssemblyError("Apple Metal slot exceeds u8".into()))?;
            let target = match row.kind {
                resource_kind::SAMPLED_TEXTURE => msl::BindTarget {
                    texture: Some(slot),
                    ..msl::BindTarget::default()
                },
                resource_kind::SAMPLER | resource_kind::COMPARISON_SAMPLER => msl::BindTarget {
                    sampler: Some(msl::BindSamplerTarget::Resource(slot)),
                    ..msl::BindTarget::default()
                },
                _ => msl::BindTarget {
                    buffer: Some(slot),
                    ..msl::BindTarget::default()
                },
            };
            resources.resources.insert(resource_binding, target);
        }
        result.insert(entry.name.clone(), resources);
    }
    Ok(result)
}

fn interface_type(
    module: &naga::Module,
    ty: naga::Handle<naga::Type>,
) -> Result<u8, ShaderAssemblyError> {
    use naga::{ScalarKind as K, TypeInner as T, VectorSize as V};

    let numeric = |kind: K, width: u8, components: u8| -> Result<u8, ShaderAssemblyError> {
        if kind != K::Bool && width != 4 {
            return Err(ShaderAssemblyError(format!(
                "Apple Metal reflection supports only 32-bit shader interfaces, got {kind:?}{width}"
            )));
        }
        match (kind, components) {
            (K::Float, 1) => Ok(0),
            (K::Float, 2) => Ok(1),
            (K::Float, 3) => Ok(2),
            (K::Float, 4) => Ok(3),
            (K::Sint, 1) => Ok(4),
            (K::Sint, 2) => Ok(5),
            (K::Sint, 3) => Ok(6),
            (K::Sint, 4) => Ok(7),
            (K::Uint, 1) => Ok(8),
            (K::Uint, 2) => Ok(9),
            (K::Uint, 3) => Ok(10),
            (K::Uint, 4) => Ok(11),
            (K::Bool, 1) => Ok(12),
            _ => Err(ShaderAssemblyError(format!(
                "Apple Metal reflection does not support {kind:?} shader interfaces with {components} components"
            ))),
        }
    };

    match module.types[ty].inner {
        T::Scalar(scalar) => numeric(scalar.kind, scalar.width, 1),
        T::Vector { size, scalar } => numeric(
            scalar.kind,
            scalar.width,
            match size {
                V::Bi => 2,
                V::Tri => 3,
                V::Quad => 4,
            },
        ),
        ref other => Err(ShaderAssemblyError(format!(
            "Apple Metal reflection does not support shader interface type {other:?}"
        ))),
    }
}

fn interface_binding(binding: &naga::Binding) -> Result<(u8, u16, u8, u8), ShaderAssemblyError> {
    match *binding {
        naga::Binding::BuiltIn(builtin) => {
            let value = match builtin {
                naga::BuiltIn::VertexIndex => 0,
                naga::BuiltIn::InstanceIndex => 1,
                naga::BuiltIn::Position { .. } => 2,
                naga::BuiltIn::FrontFacing => 3,
                naga::BuiltIn::FragDepth => 4,
                naga::BuiltIn::SampleIndex => 5,
                naga::BuiltIn::SampleMask => 6,
                other => {
                    return Err(ShaderAssemblyError(format!(
                        "Apple Metal supplemental reflection does not support builtin {other:?}"
                    )));
                }
            };
            Ok((1, value, u8::MAX, u8::MAX))
        }
        naga::Binding::Location {
            location,
            interpolation,
            sampling,
            blend_src,
            per_primitive,
        } => {
            if blend_src.is_some() || per_primitive {
                return Err(ShaderAssemblyError(
                    "Apple Metal supplemental reflection does not support dual-source or per-primitive locations"
                        .into(),
                ));
            }
            let interpolation = match interpolation {
                None => u8::MAX,
                Some(naga::Interpolation::Perspective) => 0,
                Some(naga::Interpolation::Linear) => 1,
                Some(naga::Interpolation::Flat) => 2,
                Some(other) => {
                    return Err(ShaderAssemblyError(format!(
                        "Apple Metal supplemental reflection does not support interpolation {other:?}"
                    )));
                }
            };
            let sampling = match sampling {
                None => u8::MAX,
                Some(naga::Sampling::Center) => 0,
                Some(naga::Sampling::Centroid) => 1,
                Some(naga::Sampling::Sample) => 2,
                Some(naga::Sampling::First) => 3,
                Some(naga::Sampling::Either) => 4,
            };
            Ok((
                0,
                u16::try_from(location).map_err(|_| {
                    ShaderAssemblyError(format!(
                        "shader interface location {location} exceeds supplemental reflection u16"
                    ))
                })?,
                interpolation,
                sampling,
            ))
        }
    }
}

fn collect_interface(
    module: &naga::Module,
    ty: naga::Handle<naga::Type>,
    binding: Option<&naga::Binding>,
    result: &mut Vec<InterfaceVariable>,
) -> Result<(), ShaderAssemblyError> {
    if let Some(binding) = binding {
        let (binding_kind, binding_value, interpolation, sampling) = interface_binding(binding)?;
        result.push(InterfaceVariable {
            binding_kind,
            binding_value,
            interface_type: interface_type(module, ty)?,
            interpolation,
            sampling,
        });
        return Ok(());
    }

    let naga::TypeInner::Struct { ref members, .. } = module.types[ty].inner else {
        return Err(ShaderAssemblyError(
            "Apple Metal entry-point interface value has neither a binding nor bound struct members"
                .into(),
        ));
    };
    for member in members {
        collect_interface(module, member.ty, member.binding.as_ref(), result)?;
    }
    Ok(())
}

fn reflect_interface(
    module: &naga::Module,
    entry: &naga::EntryPoint,
) -> Result<(Vec<InterfaceVariable>, Vec<InterfaceVariable>), ShaderAssemblyError> {
    let mut inputs = Vec::new();
    for argument in &entry.function.arguments {
        collect_interface(module, argument.ty, argument.binding.as_ref(), &mut inputs)?;
    }
    let mut outputs = Vec::new();
    if let Some(result) = &entry.function.result {
        collect_interface(module, result.ty, result.binding.as_ref(), &mut outputs)?;
    }
    for (label, variables) in [("input", &inputs), ("output", &outputs)] {
        if variables.len() > u8::MAX as usize {
            return Err(ShaderAssemblyError(format!(
                "Apple Metal {label} interface count exceeds supplemental reflection u8"
            )));
        }
        let mut identities = BTreeSet::new();
        for variable in variables {
            if !identities.insert((variable.binding_kind, variable.binding_value)) {
                return Err(ShaderAssemblyError(format!(
                    "Apple Metal entry '{}' has duplicate reflected {label} binding {}",
                    entry.name, variable.binding_value
                )));
            }
        }
    }
    Ok((inputs, outputs))
}

fn put_u16(bytes: &mut Vec<u8>, value: u16) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn put_u32(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn put_string(bytes: &mut Vec<u8>, value: &str) -> Result<(), ShaderAssemblyError> {
    put_u16(
        bytes,
        u16::try_from(value.len()).map_err(|_| {
            ShaderAssemblyError("Apple Metal entry-point name exceeds RSTB u16".into())
        })?,
    );
    bytes.extend_from_slice(value.as_bytes());
    Ok(())
}

fn encode_interface(bytes: &mut Vec<u8>, variables: &[InterfaceVariable]) {
    for variable in variables {
        bytes.push(variable.binding_kind);
        put_u16(bytes, variable.binding_value);
        bytes.extend_from_slice(&[
            variable.interface_type,
            variable.interpolation,
            variable.sampling,
        ]);
    }
}

fn global_for_binding<'module>(
    module: &'module naga::Module,
    group: u8,
    binding: u8,
) -> Result<&'module naga::GlobalVariable, ShaderAssemblyError> {
    let mut matches = module.global_variables.iter().filter_map(|(_, global)| {
        let resource = global.binding?;
        (resource.group == u32::from(group) && resource.binding == u32::from(binding))
            .then_some(global)
    });
    let global = matches.next().ok_or_else(|| {
        ShaderAssemblyError(format!(
            "Apple Metal reflection cannot find group {group} binding {binding}"
        ))
    })?;
    if matches.next().is_some() {
        return Err(ShaderAssemblyError(format!(
            "Apple Metal reflection found duplicate group {group} binding {binding}"
        )));
    }
    Ok(global)
}

fn encode_supplemental_reflection(
    module: &naga::Module,
    entries: &[WholeModuleEntry],
    rows: &[BindingMapEntry],
    source_container: &[u8],
    binding_map: &[u8],
) -> Result<Vec<u8>, ShaderAssemblyError> {
    if module.entry_points.len() != entries.len() || entries.len() > u8::MAX as usize {
        return Err(ShaderAssemblyError(
            "Apple Metal entry table exceeds supplemental reflection limits".into(),
        ));
    }
    if rows.len() > u16::MAX as usize {
        return Err(ShaderAssemblyError(
            "Apple Metal binding reflection count exceeds u16".into(),
        ));
    }

    let mut layouter = Layouter::default();
    layouter
        .update(module.to_ctx())
        .map_err(|error| ShaderAssemblyError(format!("Apple Metal layout: {error}")))?;

    let mut bytes = vec![SUPPLEMENTAL_REFLECTION_VERSION];
    bytes.extend_from_slice(&Sha256::digest(source_container));
    bytes.extend_from_slice(&Sha256::digest(binding_map));
    bytes.push(entries.len() as u8);
    for (entry, wire_entry) in module.entry_points.iter().zip(entries) {
        bytes.push(stage_wire(entry.stage)?);
        put_string(&mut bytes, &wire_entry.logical)?;
        put_string(&mut bytes, &wire_entry.physical)?;
        let workgroup_size = if entry.stage == naga::ShaderStage::Compute {
            entry.workgroup_size
        } else {
            [1, 1, 1]
        };
        if workgroup_size.contains(&0) {
            return Err(ShaderAssemblyError(format!(
                "Apple Metal entry '{}' has a zero workgroup dimension",
                entry.name
            )));
        }
        for dimension in workgroup_size {
            put_u32(&mut bytes, dimension);
        }
        let (inputs, outputs) = reflect_interface(module, entry)?;
        bytes.extend_from_slice(&[inputs.len() as u8, outputs.len() as u8]);
        encode_interface(&mut bytes, &inputs);
        encode_interface(&mut bytes, &outputs);
    }

    put_u16(&mut bytes, rows.len() as u16);
    for row in rows {
        let global = global_for_binding(module, row.group, row.binding)?;
        // Only a buffer has a size; a texture or sampler reflects none.
        let buffer = row.kind == resource_kind::UNIFORM_BUFFER;
        let min_buffer_size = if buffer { u64::from(layouter[global.ty].size) } else { 0 };
        if buffer && min_buffer_size == 0 {
            return Err(ShaderAssemblyError(format!(
                "Apple Metal uniform group {} binding {} has zero minimum size",
                row.group, row.binding
            )));
        }
        bytes.extend_from_slice(&[row.group, row.binding]);
        put_u16(&mut bytes, 1);
        bytes.extend_from_slice(&min_buffer_size.to_le_bytes());
    }
    if bytes.len() > u16::MAX as usize {
        return Err(ShaderAssemblyError(
            "Apple Metal supplemental reflection exceeds RSTB section u16".into(),
        ));
    }
    Ok(bytes)
}

pub(crate) fn assemble_metal(
    module: &naga::Module,
    info: &naga::valid::ModuleInfo,
    reflected: &[ReflectedBinding],
) -> Result<MetalAssembly, ShaderAssemblyError> {
    refuse_unreadable_resources(module, reflected)?;
    let rows = allocate_binding_map(reflected)?;
    validate_native_binding_shapes(module, &rows)?;
    let per_entry_point_map = entry_point_resource_map(module, info, &rows)?;
    let options = msl::Options {
        // Published iOS artifacts target the existing ios-metal2.2 runtime
        // floor. This also keeps generated source deterministic across hosts.
        lang_version: (2, 2),
        per_entry_point_map,
        inline_samplers: Vec::new(),
        spirv_cross_compatibility: false,
        fake_missing_bindings: false,
        bounds_check_policies: BoundsCheckPolicies::default(),
        zero_initialize_workgroup_memory: true,
        force_loop_bounding: true,
    };
    let pipeline_options = msl::PipelineOptions {
        entry_point: None,
        allow_and_force_point_size: false,
        vertex_pulling_transform: false,
        vertex_buffer_mappings: Vec::new(),
    };
    let (source, translation) = msl::write_string(module, info, &options, &pipeline_options)
        .map_err(|error| ShaderAssemblyError(format!("MSL write: {error}")))?;
    if source.is_empty() || source.len() > MAX_SHADER_MODULE_BYTES {
        return Err(ShaderAssemblyError(format!(
            "Apple Metal MSL module size must be between 1 and {MAX_SHADER_MODULE_BYTES} bytes"
        )));
    }
    if translation.entry_point_names.len() != module.entry_points.len() {
        return Err(ShaderAssemblyError(
            "Naga returned an incomplete Apple Metal entry-point table".into(),
        ));
    }
    let entries = module
        .entry_points
        .iter()
        .zip(&translation.entry_point_names)
        .map(|(entry, physical)| {
            let physical = physical.as_ref().map_err(|error| {
                ShaderAssemblyError(format!(
                    "MSL entry '{}' translation failed: {error}",
                    entry.name
                ))
            })?;
            Ok(WholeModuleEntry {
                stage: stage_wire(entry.stage)?,
                logical: entry.name.clone(),
                physical: physical.clone(),
            })
        })
        .collect::<Result<Vec<_>, ShaderAssemblyError>>()?;
    let source_container = encode_whole_module_source_container(&entries, source.as_bytes())
        .ok_or_else(|| ShaderAssemblyError("MSL module exceeds RSTB v4 wire limits".into()))?;
    let binding_map = encode_binding_map_blob(&rows);
    let supplemental_reflection =
        encode_supplemental_reflection(module, &entries, &rows, &source_container, &binding_map)?;
    Ok(MetalAssembly {
        source_container,
        binding_map,
        supplemental_reflection,
    })
}

#[cfg(test)]
mod tests {
    use naga::valid::{Capabilities, ValidationFlags, Validator};

    use super::*;
    use crate::shader::reflect::{decode_binding_map_blob, reflect_validated_bindings};
    use crate::shader::rstb::decode_whole_module_source_container;

    const UBO_WGSL: &str = include_str!("../../fixtures/ubo_triangle.wgsl");

    fn compile(source: &str) -> Result<MetalAssembly, ShaderAssemblyError> {
        let module = naga::front::wgsl::parse_str(source)
            .map_err(|error| ShaderAssemblyError(format!("wgsl parse: {error:?}")))?;
        let info = Validator::new(ValidationFlags::all(), Capabilities::all())
            .validate(&module)
            .map_err(|error| ShaderAssemblyError(format!("validate: {error:?}")))?;
        let reflected = reflect_validated_bindings(&module, &info)?;
        assemble_metal(&module, &info, &reflected)
    }

    #[test]
    fn shaders_bind_textures_and_samplers_in_their_own_slots() {
        let source = r#"
@group(0) @binding(0) var<uniform> globals: vec4<f32>;
@group(1) @binding(0) var color_texture: texture_2d<f32>;
@group(1) @binding(1) var color_sampler: sampler;
@vertex fn vs_main() -> @builtin(position) vec4<f32> { return globals; }
@fragment fn fs_main() -> @location(0) vec4<f32> {
    return textureSample(color_texture, color_sampler, vec2<f32>(0.5)) * globals;
}
"#;
        let assembly = compile(source).expect("a shader that reads a texture compiles");
        let bindings =
            decode_binding_map_blob(&assembly.binding_map).expect("target-10 binding map decodes");
        let slots: Vec<_> = bindings
            .iter()
            .map(|row| ((row.group, row.binding, row.kind), row.backend_slot))
            .collect();
        assert_eq!(
            slots,
            [
                ((0, 0, resource_kind::UNIFORM_BUFFER), [0, 0, SLOT_ABSENT]),
                ((1, 0, resource_kind::SAMPLED_TEXTURE), [SLOT_ABSENT, 0, SLOT_ABSENT]),
                ((1, 1, resource_kind::SAMPLER), [SLOT_ABSENT, 0, SLOT_ABSENT]),
            ],
            "each kind counts its own slots"
        );
        let source = decode_whole_module_source_container(&assembly.source_container)
            .expect("target-2 source container decodes");
        let source_text = std::str::from_utf8(&source.source).expect("MSL is UTF-8");
        assert!(source_text.contains("[[texture(0)]]"), "{source_text}");
        assert!(source_text.contains("[[sampler(0)]]"), "{source_text}");
        assert!(source_text.contains("[[buffer(0)]]"), "{source_text}");
    }

    #[test]
    fn emits_msl_native_slots_and_digest_bound_reflection() {
        let assembly = compile(UBO_WGSL).expect("UBO shader compiles to Metal");
        let source = decode_whole_module_source_container(&assembly.source_container)
            .expect("target-2 source container decodes");
        let source_text = std::str::from_utf8(&source.source).expect("MSL is UTF-8");
        assert!(source_text.contains("metal_stdlib"));
        assert_eq!(source.entries.len(), 2);
        assert_eq!(source.entries[0].logical, "vs_main");
        assert_eq!(source.entries[1].logical, "fs_main");

        let bindings =
            decode_binding_map_blob(&assembly.binding_map).expect("target-10 binding map decodes");
        assert_eq!(bindings.len(), 1);
        assert_eq!(bindings[0].group, 0);
        assert_eq!(bindings[0].binding, 0);
        assert_eq!(bindings[0].backend_slot, [SLOT_ABSENT, 0, SLOT_ABSENT]);

        assert_eq!(assembly.supplemental_reflection[0], 1);
        assert_eq!(
            &assembly.supplemental_reflection[1..33],
            Sha256::digest(&assembly.source_container).as_slice(),
        );
        assert_eq!(
            &assembly.supplemental_reflection[33..65],
            Sha256::digest(&assembly.binding_map).as_slice(),
        );
    }

    #[test]
    fn allocates_buffer_slots_independently_per_stage_and_across_groups() {
        let assembly = compile(
            r#"
struct Data { value: vec4<f32> }
@group(0) @binding(0) var<uniform> both: Data;
@group(3) @binding(7) var<uniform> fragment_only: Data;
@vertex fn vs_main() -> @builtin(position) vec4<f32> { return both.value; }
@fragment fn fs_main() -> @location(0) vec4<f32> { return both.value + fragment_only.value; }
"#,
        )
        .expect("portable uniform shader compiles");
        let bindings = decode_binding_map_blob(&assembly.binding_map).expect("map decodes");
        assert_eq!(bindings[0].backend_slot, [0, 0, SLOT_ABSENT]);
        assert_eq!(bindings[1].backend_slot, [SLOT_ABSENT, 1, SLOT_ABSENT]);
        assert_eq!(bindings[1].backend_space, 3);
    }

    /// What a 3D drawing reads: a shadow map through a comparison sampler
    /// and an environment through a cube texture.
    #[test]
    fn shadow_maps_and_cube_textures_take_texture_and_sampler_slots() {
        let assembly = compile(
            r#"
@group(0) @binding(0) var shadow_map: texture_depth_2d;
@group(0) @binding(1) var shadow_sampler: sampler_comparison;
@group(0) @binding(2) var environment: texture_cube<f32>;
@group(0) @binding(3) var environment_sampler: sampler;
@vertex fn vs_main() -> @builtin(position) vec4<f32> { return vec4<f32>(0.0); }
@fragment fn fs_main() -> @location(0) vec4<f32> {
    let lit = textureSampleCompare(shadow_map, shadow_sampler, vec2<f32>(0.5), 0.5);
    return textureSample(environment, environment_sampler, vec3<f32>(0.0, 0.0, 1.0)) * lit;
}
"#,
        )
        .expect("a shader that reads a shadow map and a cube texture compiles");
        let bindings = decode_binding_map_blob(&assembly.binding_map).expect("target-10 binding map decodes");
        let slots: Vec<_> = bindings.iter().map(|row| (row.binding, row.kind, row.backend_slot[1])).collect();
        assert_eq!(
            slots,
            [
                (0, resource_kind::SAMPLED_TEXTURE, 0),
                (1, resource_kind::COMPARISON_SAMPLER, 0),
                (2, resource_kind::SAMPLED_TEXTURE, 1),
                (3, resource_kind::SAMPLER, 1),
            ]
        );
        let source = decode_whole_module_source_container(&assembly.source_container)
            .expect("target-2 source container decodes");
        let source_text = std::str::from_utf8(&source.source).expect("MSL is UTF-8");
        assert!(source_text.contains("depth2d<float"), "{source_text}");
        assert!(source_text.contains("texturecube<float"), "{source_text}");
        assert!(source_text.contains("sample_compare"), "{source_text}");
    }

    #[test]
    fn rejects_native_shapes_ore_cannot_bind() {
        let storage_error = compile(
            r#"
struct Trail { points: array<vec4<f32>, 4> }
@group(0) @binding(0) var<storage, read> trail: Trail;
@vertex fn vs_main() -> @builtin(position) vec4<f32> { return vec4<f32>(0.0); }
@fragment fn fs_main() -> @location(0) vec4<f32> { return trail.points[0]; }
"#,
        )
        .expect_err("storage buffers are not bound");
        assert_eq!(
            storage_error.0,
            "Apple platforms cannot draw this shader: it declares \
             the storage buffer `trail` (@group(0) @binding(0)), \
             and a shader reads only uniform buffers, textures and samplers there. \
             Pass values in a `var<uniform>` and pictures in a texture with a sampler, \
             and keep anything carried from one frame to the next in a texture the script draws into"
        );

        let group_error = compile(
            r#"
struct Data { value: vec4<f32> }
@group(4) @binding(0) var<uniform> data: Data;
@vertex fn vs_main() -> @builtin(position) vec4<f32> { return data.value; }
@fragment fn fs_main() -> @location(0) vec4<f32> { return data.value; }
"#,
        )
        .expect_err("group four is outside ORE");
        assert!(group_error.to_string().contains("four bind groups"));
    }
}
