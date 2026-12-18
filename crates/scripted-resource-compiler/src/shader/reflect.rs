//! WGSL reflection and Rive `BindingMap` v2 encoding.
//!
//! Extracts the per-resource binding info the `BindingMap` row needs
//! (`ore_binding_map.hpp`): group, binding, `ResourceKind`, stage mask, and
//! texture reflection. WebGPU's target-16 identity map preserves authored
//! `@group` / `@binding`: `backendSpace = group`, and every visible stage's
//! backend slot is the authored binding while non-visible stages are absent.
//!
//! Numeric enum values mirror `ore_binding_map.hpp` exactly (frozen RSTB schema).

#[cfg(test)]
use naga::valid::{Capabilities, ValidationFlags, Validator};

use crate::shader::ShaderAssemblyError;

/// `ResourceKind` numeric values from `ore_binding_map.hpp`.
pub(crate) mod resource_kind {
    pub const UNIFORM_BUFFER: u8 = 0;
    pub const STORAGE_BUFFER_RO: u8 = 1;
    pub const STORAGE_BUFFER_RW: u8 = 2;
    pub const SAMPLED_TEXTURE: u8 = 3;
    pub const STORAGE_TEXTURE: u8 = 4;
    pub const SAMPLER: u8 = 5;
    pub const COMPARISON_SAMPLER: u8 = 6;
}

/// `TextureViewDim` numeric values from `ore_binding_map.hpp`.
pub(crate) mod tex_view_dim {
    pub const UNDEFINED: u8 = 0;
    pub const D1: u8 = 1;
    pub const D2: u8 = 2;
    pub const D2_ARRAY: u8 = 3;
    pub const CUBE: u8 = 4;
    pub const CUBE_ARRAY: u8 = 5;
    pub const D3: u8 = 6;
}

/// `TextureSampleType` numeric values from `ore_binding_map.hpp`.
pub(crate) mod tex_sample_type {
    pub const UNDEFINED: u8 = 0;
    pub const FLOAT: u8 = 1;
    // 2 is Rive's UnfilterableFloat value; naga's WGSL reflection does not
    // distinguish it from Float, so this compiler never emits that value.
    pub const DEPTH: u8 = 3;
    pub const SINT: u8 = 4;
    pub const UINT: u8 = 5;
}

/// Stage mask bits from `ore_binding_map.hpp` (`kStage*`).
pub(crate) const STAGE_VERTEX: u8 = 1 << 0;
pub(crate) const STAGE_FRAGMENT: u8 = 1 << 1;
pub(crate) const STAGE_COMPUTE: u8 = 1 << 2;

/// One reflected resource binding before WebGPU identity-slot projection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReflectedBinding {
    pub group: u8,
    pub binding: u8,
    pub kind: u8,       // resource_kind::*
    pub stage_mask: u8, // STAGE_* bits
    pub tex_view_dim: u8,
    pub tex_sample_type: u8,
    pub multisampled: bool,
}

fn image_dim(dim: naga::ImageDimension, arrayed: bool) -> u8 {
    use naga::ImageDimension as D;
    match dim {
        D::D1 => tex_view_dim::D1,
        D::D2 => {
            if arrayed {
                tex_view_dim::D2_ARRAY
            } else {
                tex_view_dim::D2
            }
        }
        D::Cube => {
            if arrayed {
                tex_view_dim::CUBE_ARRAY
            } else {
                tex_view_dim::CUBE
            }
        }
        D::D3 => tex_view_dim::D3,
    }
}

fn scalar_sample_type(kind: naga::ScalarKind) -> u8 {
    use naga::ScalarKind as K;
    match kind {
        K::Sint => tex_sample_type::SINT,
        K::Uint => tex_sample_type::UINT,
        _ => tex_sample_type::FLOAT, // Float/Bool/etc -> Float
    }
}

/// Reflect a WGSL module's resource bindings into the binding IR.
#[cfg(test)]
pub(crate) fn reflect_bindings(
    wgsl_source: &str,
) -> Result<Vec<ReflectedBinding>, ShaderAssemblyError> {
    let module = naga::front::wgsl::parse_str(wgsl_source)
        .map_err(|e| ShaderAssemblyError(e.emit_to_string(wgsl_source)))?;
    let mut validator = Validator::new(ValidationFlags::all(), Capabilities::all());
    let info = validator
        .validate(&module)
        .map_err(|e| ShaderAssemblyError(e.emit_to_string(wgsl_source)))?;
    reflect_validated_bindings(&module, &info)
}

pub(crate) fn reflect_validated_bindings(
    module: &naga::Module,
    info: &naga::valid::ModuleInfo,
) -> Result<Vec<ReflectedBinding>, ShaderAssemblyError> {
    let mut out = Vec::new();

    for (handle, gv) in module.global_variables.iter() {
        let Some(resource_binding) = gv.binding else {
            continue; // not a bound resource (private/workgroup/etc.)
        };
        let group = u8::try_from(resource_binding.group).map_err(|_| {
            ShaderAssemblyError(format!(
                "WGSL group {} exceeds the RSTB v4 u8 binding-map field",
                resource_binding.group
            ))
        })?;
        let binding = u8::try_from(resource_binding.binding).map_err(|_| {
            ShaderAssemblyError(format!(
                "WGSL binding {} exceeds the RSTB v4 u8 binding-map field",
                resource_binding.binding
            ))
        })?;

        let ty = &module.types[gv.ty].inner;
        let (kind, view_dim, sample_type, multi) = match gv.space {
            naga::AddressSpace::Uniform => (
                resource_kind::UNIFORM_BUFFER,
                tex_view_dim::UNDEFINED,
                tex_sample_type::UNDEFINED,
                false,
            ),
            naga::AddressSpace::Storage { access } => {
                let kind = if access.contains(naga::StorageAccess::STORE) {
                    resource_kind::STORAGE_BUFFER_RW
                } else {
                    resource_kind::STORAGE_BUFFER_RO
                };
                (
                    kind,
                    tex_view_dim::UNDEFINED,
                    tex_sample_type::UNDEFINED,
                    false,
                )
            }
            naga::AddressSpace::Handle => match ty {
                naga::TypeInner::Image {
                    dim,
                    arrayed,
                    class,
                } => match class {
                    naga::ImageClass::Sampled { kind, multi } => (
                        resource_kind::SAMPLED_TEXTURE,
                        image_dim(*dim, *arrayed),
                        scalar_sample_type(*kind),
                        *multi,
                    ),
                    naga::ImageClass::Depth { multi } => (
                        resource_kind::SAMPLED_TEXTURE,
                        image_dim(*dim, *arrayed),
                        tex_sample_type::DEPTH,
                        *multi,
                    ),
                    naga::ImageClass::Storage { .. } => (
                        resource_kind::STORAGE_TEXTURE,
                        image_dim(*dim, *arrayed),
                        tex_sample_type::UNDEFINED,
                        false,
                    ),
                    other => {
                        return Err(ShaderAssemblyError(format!(
                            "WGSL binding group {group} binding {binding} uses unsupported image class {other:?}"
                        )));
                    }
                },
                naga::TypeInner::Sampler { comparison } => {
                    let kind = if *comparison {
                        resource_kind::COMPARISON_SAMPLER
                    } else {
                        resource_kind::SAMPLER
                    };
                    (
                        kind,
                        tex_view_dim::UNDEFINED,
                        tex_sample_type::UNDEFINED,
                        false,
                    )
                }
                other => {
                    return Err(ShaderAssemblyError(format!(
                        "WGSL binding group {group} binding {binding} uses unsupported handle type {other:?}"
                    )));
                }
            },
            other => {
                return Err(ShaderAssemblyError(format!(
                    "WGSL binding group {group} binding {binding} uses unsupported address space {other:?}"
                )));
            }
        };

        // Stage mask: which entry points reference this global.
        let mut stage_mask = 0u8;
        for (i, ep) in module.entry_points.iter().enumerate() {
            let fi = info.get_entry_point(i);
            if !fi[handle].is_empty() {
                stage_mask |= match ep.stage {
                    naga::ShaderStage::Vertex => STAGE_VERTEX,
                    naga::ShaderStage::Fragment => STAGE_FRAGMENT,
                    naga::ShaderStage::Compute => STAGE_COMPUTE,
                    _ => 0, // task/mesh/ray stages not used by GPU-canvas shaders
                };
            }
        }

        out.push(ReflectedBinding {
            group,
            binding,
            kind,
            stage_mask,
            tex_view_dim: view_dim,
            tex_sample_type: sample_type,
            multisampled: multi,
        });
    }

    // Deterministic order: by (group, binding).
    out.sort_by_key(|b| (b.group, b.binding));
    Ok(out)
}

/// Project reflected WGSL resources into the identity layout consumed by
/// Rive's WebGPU backend. This is target 16's semantic contract.
pub(crate) fn identity_binding_map_entries(reflected: &[ReflectedBinding]) -> Vec<BindingMapEntry> {
    reflected
        .iter()
        .map(|binding| {
            let authored_slot = u16::from(binding.binding);
            let mut backend_slot = [SLOT_ABSENT; 3];
            if binding.stage_mask & STAGE_VERTEX != 0 {
                backend_slot[0] = authored_slot;
            }
            if binding.stage_mask & STAGE_FRAGMENT != 0 {
                backend_slot[1] = authored_slot;
            }
            if binding.stage_mask & STAGE_COMPUTE != 0 {
                backend_slot[2] = authored_slot;
            }
            BindingMapEntry {
                group: binding.group,
                binding: binding.binding,
                kind: binding.kind,
                stage_mask: binding.stage_mask,
                backend_space: binding.group,
                backend_slot,
                tex_view_dim: binding.tex_view_dim,
                tex_sample_type: binding.tex_sample_type,
                multisampled: binding.multisampled,
            }
        })
        .collect()
}

// --- BindingMap blob (RSTB sidecar target 16 for WGSL) ---
//
// Mirrors `BindingMap::toBlob` (`ore_binding_map.cpp`). Header (12 bytes):
//   [0] u8 blob_version (=3)   [1] u8 allocator_version (=2)
//   [2] u16LE entry_wire_size (=18)   [4] u32LE entry_count
//   [8] u16LE group_wire_size (=9)   [10] u16LE group_count
// Each 18-byte entry (sorted by (group, binding); `fromBlob` trusts sorted):
//   [0] group [1] binding [2] kind [3] stageMask [4] backendSpace
//   [5] u16LE slot[VS] [7] u16LE slot[FS] [9] u16LE slot[CS]
//   [11] texViewDim [12] texSampleType [13] multisampled(0/1)
//   [14] u32LE minBindingSize (UBO only, 0 = no minimum)
//
// Target 16 uses `identity_binding_map_entries`; this encoder only owns the
// frozen byte representation.

/// Per-stage slot sentinel for "not visible to this stage" (`kAbsent`).
pub(crate) const SLOT_ABSENT: u16 = u16::MAX;

/// One finalized BindingMap row (slots already allocated). Mirrors
/// `BindingMap::Entry`. `backend_slot` is `[VS, FS, CS]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BindingMapEntry {
    pub group: u8,
    pub binding: u8,
    pub kind: u8,
    pub stage_mask: u8,
    pub backend_space: u8,
    pub backend_slot: [u16; 3],
    pub tex_view_dim: u8,
    pub tex_sample_type: u8,
    pub multisampled: bool,
}

pub(crate) fn encode_binding_map_blob(entries: &[BindingMapEntry]) -> Vec<u8> {
    use nux_ore_metal::binding_map::{
        BindingMap, Entry, ResourceKind, TextureSampleType, TextureViewDim,
    };
    let mut map = BindingMap::default();
    for e in entries {
        map.push(&Entry {
            group: e.group,
            binding: e.binding,
            kind: ResourceKind(e.kind),
            stageMask: e.stage_mask,
            backendSpace: e.backend_space,
            backendSlot: e.backend_slot,
            textureViewDim: TextureViewDim(e.tex_view_dim),
            textureSampleType: TextureSampleType(e.tex_sample_type),
            textureMultisampled: e.multisampled,
            // 0 is the runtime's "no uniform minimum"; this compiler does not
            // reflect WGSL uniform block sizes (upstream edcf7d9d) yet.
            minBindingSize: 0,
        });
    }
    map.finalize();
    map.computeLayoutIds();
    map.toBlob()
}

/// Decode a BindingMap blob (mirrors `BindingMap::fromBlob`) for round-trip
/// verification. Returns None on version/size mismatch (loud-fail behavior).
pub(crate) fn decode_binding_map_blob(b: &[u8]) -> Option<Vec<BindingMapEntry>> {
    use nux_ore_metal::binding_map::BindingMap;
    let mut map = BindingMap::default();
    if !BindingMap::fromBlob(Some(b), b.len(), Some(&mut map)) || map.toBlob() != b {
        return None;
    }
    Some(
        map.entries()
            .iter()
            .map(|e| BindingMapEntry {
                group: e.group,
                binding: e.binding,
                kind: e.kind.0,
                stage_mask: e.stageMask,
                backend_space: e.backendSpace,
                backend_slot: e.backendSlot,
                tex_view_dim: e.textureViewDim.0,
                tex_sample_type: e.textureSampleType.0,
                multisampled: e.textureMultisampled,
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    // A UBO (camera) used in vertex, a 2D float texture + sampler used in
    // fragment — the canonical "textured 3D" binding set.
    const WGSL: &str = r#"
struct Camera { mvp: mat4x4<f32> }
@group(0) @binding(0) var<uniform> camera: Camera;
@group(0) @binding(1) var tex: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;

@vertex
fn vs_main(@location(0) pos: vec3<f32>) -> @builtin(position) vec4<f32> {
    return camera.mvp * vec4<f32>(pos, 1.0);
}

@fragment
fn fs_main(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    return textureSample(tex, samp, p.xy);
}
"#;

    #[test]
    fn reflects_ubo_texture_sampler() {
        let b = reflect_bindings(WGSL).expect("reflection should succeed");
        assert_eq!(b.len(), 3, "ubo + texture + sampler, got {b:?}");

        // group 0, binding 0: uniform buffer, vertex-visible.
        assert_eq!(b[0].group, 0);
        assert_eq!(b[0].binding, 0);
        assert_eq!(b[0].kind, resource_kind::UNIFORM_BUFFER);
        assert_eq!(b[0].stage_mask & STAGE_VERTEX, STAGE_VERTEX);

        // binding 1: sampled 2D float texture, fragment-visible.
        assert_eq!(b[1].binding, 1);
        assert_eq!(b[1].kind, resource_kind::SAMPLED_TEXTURE);
        assert_eq!(b[1].tex_view_dim, tex_view_dim::D2);
        assert_eq!(b[1].tex_sample_type, tex_sample_type::FLOAT);
        assert_eq!(b[1].stage_mask & STAGE_FRAGMENT, STAGE_FRAGMENT);

        // binding 2: non-comparison sampler.
        assert_eq!(b[2].binding, 2);
        assert_eq!(b[2].kind, resource_kind::SAMPLER);
    }

    #[test]
    fn no_bindings_for_plain_shader() {
        const PLAIN: &str = r#"
@vertex fn vs_main() -> @builtin(position) vec4<f32> { return vec4<f32>(0.0); }
"#;
        assert!(reflect_bindings(PLAIN).expect("ok").is_empty());
    }

    #[test]
    fn webgpu_identity_map_uses_authored_binding_only_for_visible_stages() {
        const BOTH_STAGES: &str = r#"
struct Uniforms { value: vec4<f32> }
@group(3) @binding(7) var<uniform> uniforms: Uniforms;

@vertex
fn custom_vertex() -> @builtin(position) vec4<f32> {
    return vec4<f32>(uniforms.value.xy, 0.0, 1.0);
}

@fragment
fn custom_fragment() -> @location(0) vec4<f32> {
    return uniforms.value;
}
"#;
        let reflected = reflect_bindings(BOTH_STAGES).expect("WGSL reflects");
        let entries = identity_binding_map_entries(&reflected);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].group, 3);
        assert_eq!(entries[0].binding, 7);
        assert_eq!(entries[0].backend_space, 3);
        assert_eq!(entries[0].stage_mask, STAGE_VERTEX | STAGE_FRAGMENT);
        assert_eq!(entries[0].backend_slot, [7, 7, SLOT_ABSENT]);
    }

    #[test]
    fn reflection_rejects_bindings_that_cannot_fit_the_pinned_wire_format() {
        let error = reflect_bindings(
            r#"
struct Uniforms { value: vec4<f32> }
@group(0) @binding(256) var<uniform> uniforms: Uniforms;
@fragment fn fs_main() -> @location(0) vec4<f32> { return uniforms.value; }
"#,
        )
        .expect_err("RSTB v4 stores binding identity in u8");
        assert!(error.to_string().contains("exceeds the RSTB v4 u8"));
    }

    #[test]
    fn reflection_rejects_bindings_the_rive_map_cannot_represent() {
        let error = reflect_bindings(
            r#"
@group(0) @binding(0) var video: texture_external;
@fragment fn fs_main() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }
"#,
        )
        .expect_err("Rive's ResourceKind wire enum has no external texture");
        assert!(
            error
                .to_string()
                .contains("uses unsupported image class External"),
            "{error}",
        );
    }

    #[test]
    fn binding_map_blob_is_accepted_by_runtime() {
        let blob = encode_binding_map_blob(&[]);
        let mut decoded = nux_ore_metal::binding_map::BindingMap::default();
        assert!(nux_ore_metal::binding_map::BindingMap::fromBlob(
            Some(&blob),
            blob.len(),
            Some(&mut decoded),
        ));
    }

    #[test]
    fn binding_map_blob_golden_header() {
        let blob = encode_binding_map_blob(&[]);
        assert_eq!(blob.len(), 12);
        assert_eq!(blob[0], 3); // blob version
        assert_eq!(blob[1], 2); // allocator version
        assert_eq!(u16::from_le_bytes([blob[2], blob[3]]), 18); // entry wire size
        assert_eq!(u32::from_le_bytes([blob[4], blob[5], blob[6], blob[7]]), 0);
        // count
    }

    #[test]
    fn binding_map_blob_round_trip_and_sorts() {
        // Deliberately out of (group, binding) order to exercise the sort.
        let entries = vec![
            BindingMapEntry {
                group: 0,
                binding: 2,
                kind: resource_kind::SAMPLER,
                stage_mask: STAGE_FRAGMENT,
                backend_space: 0,
                backend_slot: [SLOT_ABSENT, 0, SLOT_ABSENT],
                tex_view_dim: tex_view_dim::UNDEFINED,
                tex_sample_type: tex_sample_type::UNDEFINED,
                multisampled: false,
            },
            BindingMapEntry {
                group: 0,
                binding: 0,
                kind: resource_kind::UNIFORM_BUFFER,
                stage_mask: STAGE_VERTEX,
                backend_space: 0,
                backend_slot: [0, SLOT_ABSENT, SLOT_ABSENT],
                tex_view_dim: tex_view_dim::UNDEFINED,
                tex_sample_type: tex_sample_type::UNDEFINED,
                multisampled: false,
            },
            BindingMapEntry {
                group: 0,
                binding: 1,
                kind: resource_kind::SAMPLED_TEXTURE,
                stage_mask: STAGE_FRAGMENT,
                backend_space: 0,
                backend_slot: [SLOT_ABSENT, 0, SLOT_ABSENT],
                tex_view_dim: tex_view_dim::D2,
                tex_sample_type: tex_sample_type::FLOAT,
                multisampled: false,
            },
        ];
        let blob = encode_binding_map_blob(&entries);
        let decoded = decode_binding_map_blob(&blob).expect("decode should succeed");
        assert_eq!(decoded.len(), 3);
        // Stored sorted by (group, binding): 0,0 / 0,1 / 0,2.
        assert_eq!(decoded[0].binding, 0);
        assert_eq!(decoded[1].binding, 1);
        assert_eq!(decoded[2].binding, 2);
        assert_eq!(decoded[0].kind, resource_kind::UNIFORM_BUFFER);
        assert_eq!(decoded[1].tex_view_dim, tex_view_dim::D2);
        assert_eq!(decoded[2].backend_slot[1], 0);
    }

    #[test]
    fn binding_map_blob_rejects_bad_version() {
        let mut blob = encode_binding_map_blob(&[]);
        blob[0] = 99;
        assert!(decode_binding_map_blob(&blob).is_none());
    }

    #[test]
    fn binding_map_blob_rejects_an_impossible_count_before_reserving() {
        let blob = [3, 2, 14, 0, 0xff, 0xff, 0xff, 0xff];
        assert!(decode_binding_map_blob(&blob).is_none());
    }
}
