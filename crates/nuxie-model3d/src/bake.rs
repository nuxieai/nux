//! Pure-Rust PBR mesh baking, unit-sphere framing, orbit camera matrices, and
//! studio lighting uniform packing for native `<model3d>` rendering.

use std::collections::HashMap;

use crate::error::ReadError;
use crate::math::{self, Matrix};
use crate::model::{AlphaMode, DEFAULT_MATERIAL, Model, Primitive, TextureRef};

/// Hard ceiling on total baked vertices across all unique meshes in one model.
/// Keeps GPU buffer allocation bounded even when un-normalled meshes expand
/// triangles or many nodes share geometry.
pub const MAX_BAKED_VERTICES: usize = 2_000_000;
/// Hard ceiling on total baked indices across all unique meshes in one model.
pub const MAX_BAKED_INDICES: usize = 6_000_000;
/// Hard ceiling on total instanced draw calls in one model.
pub const MAX_BAKED_DRAWS: usize = 4_096;
/// Hard ceiling on aggregate submitted index count across all draw instances.
pub const MAX_SUBMITTED_INDICES: usize = 12_000_000;
/// Size in bytes of the packed `ModelGlobals` UBO (`model3d_pbr.wgsl`).
pub const MODEL3D_UBO_BYTE_SIZE: usize = 304;

/// Interleaved PBR vertex (48 bytes = 12 f32s) matching `model3d_pbr.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PbrVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub color: [f32; 4],
}

impl PbrVertex {
    pub const STRIDE_BYTES: usize = 48;

    pub fn to_le_bytes(&self) -> [u8; 48] {
        let mut out = [0u8; 48];
        let floats = [
            self.position[0],
            self.position[1],
            self.position[2],
            self.normal[0],
            self.normal[1],
            self.normal[2],
            self.uv[0],
            self.uv[1],
            self.color[0],
            self.color[1],
            self.color[2],
            self.color[3],
        ];
        for (i, f) in floats.iter().enumerate() {
            out[i * 4..(i + 1) * 4].copy_from_slice(&f.to_le_bytes());
        }
        out
    }
}

/// One unique baked primitive geometry stream (shared across all instanced draws).
#[derive(Clone, Debug)]
pub struct BakedMesh {
    pub mesh: usize,
    pub primitive: usize,
    pub skin: Option<usize>,
    pub vertices: Vec<PbrVertex>,
    pub indices: Vec<u32>,
    /// Local-space centroid of the baked mesh (for back-to-front blend sorting).
    pub local_center: [f32; 3],
}

impl BakedMesh {
    pub fn vertex_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.vertices.len() * PbrVertex::STRIDE_BYTES);
        for v in &self.vertices {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }

    pub fn index_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.indices.len() * 4);
        for &idx in &self.indices {
            out.extend_from_slice(&idx.to_le_bytes());
        }
        out
    }
}

/// One draw instance referencing a shared [`BakedMesh`] by `mesh_index`.
#[derive(Clone, Debug)]
pub struct BakedDraw {
    pub mesh_index: usize,
    pub node: usize,
    pub skin: Option<usize>,
    pub world: Matrix,
    pub mirrored: bool,
    pub base_color: [f32; 4],
    pub emissive: [f32; 3],
    pub metallic: f32,
    pub roughness: f32,
    /// `0` = Opaque, `1` = Mask, `2` = Blend.
    pub alpha_mode: u8,
    pub alpha_cutoff: f32,
    pub alpha_blend: bool,
    pub double_sided: bool,
    pub base_color_texture: Option<usize>,
    pub metallic_roughness_texture: Option<usize>,
    pub emissive_texture: Option<usize>,
    /// `[offset.x, offset.y, scale.x, scale.y]` for `baseColorTexture`.
    pub base_uv_xform: [f32; 4],
    /// `[offset.x, offset.y, scale.x, scale.y]` for `metallicRoughnessTexture`.
    pub mr_uv_xform: [f32; 4],
    /// `[offset.x, offset.y, scale.x, scale.y]` for `emissiveTexture`.
    pub emissive_uv_xform: [f32; 4],
    /// `[base_rot, mr_rot, emissive_rot, 0.0]`.
    pub uv_rotations: [f32; 4],
}

fn uv_xform_and_rot(tex: Option<TextureRef>) -> ([f32; 4], f32) {
    match tex.and_then(|t| t.transform) {
        Some(t) => (
            [t.offset[0], t.offset[1], t.scale[0], t.scale[1]],
            t.rotation,
        ),
        None => ([0.0, 0.0, 1.0, 1.0], 0.0),
    }
}

/// Whole baked scene with shared unique meshes, per-node draws, and auto-framing
/// center/radius normalization.
#[derive(Clone, Debug)]
pub struct BakedScene {
    pub meshes: Vec<BakedMesh>,
    pub draws: Vec<BakedDraw>,
    pub center: [f32; 3],
    pub radius: f32,
    pub norm_scale: f32,
}

impl BakedScene {
    /// Returns the column-major normalization matrix that centers the model at
    /// the origin and scales its bounding radius to `1.0`.
    pub fn normalization_matrix(&self) -> Matrix {
        let s = self.norm_scale;
        let [cx, cy, cz] = self.center;
        [
            s,
            0.0,
            0.0,
            0.0, // col 0
            0.0,
            s,
            0.0,
            0.0, // col 1
            0.0,
            0.0,
            s,
            0.0, // col 2
            -cx * s,
            -cy * s,
            -cz * s,
            1.0, // col 3
        ]
    }
}

fn cross3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn normalize3(v: [f32; 3]) -> Option<[f32; 3]> {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    (len.is_finite() && len > 1e-6).then_some([v[0] / len, v[1] / len, v[2] / len])
}

/// Computes the blended skinning matrix for `vertex` using `prim.influences` and
/// the evaluated joint `skinning` matrices (`joint_world * inverse_bind`).
fn blended_skin_matrix(prim: &Primitive, vertex: usize, skinning: &[Matrix]) -> Matrix {
    let mut blend = [0.0f32; 16];
    let mut total = 0.0f32;
    for influences in &prim.influences {
        let joints = influences.joints[vertex];
        let weights = influences.weights[vertex];
        for (joint, weight) in joints.into_iter().zip(weights) {
            if weight == 0.0 {
                continue;
            }
            if let Some(m) = skinning.get(usize::from(joint)) {
                for (b, e) in blend.iter_mut().zip(m.iter()) {
                    *b += e * weight;
                }
                total += weight.abs();
            }
        }
    }
    if total > 0.0 && total.is_finite() {
        let inv = total.recip();
        for e in &mut blend {
            *e *= inv;
        }
        blend
    } else if let Some(first_joint) = prim.influences.first().map(|i| i.joints[vertex][0])
        && let Some(&m) = skinning.get(usize::from(first_joint))
    {
        m
    } else {
        math::IDENTITY
    }
}

/// Transforms a normal vector by the cofactor (inverse-transpose * sign(det))
/// of the upper-left 3x3 of `m`.
fn transform_normal_cofactor(m: &Matrix, n: [f32; 3]) -> [f32; 3] {
    let c0 = [m[0], m[1], m[2]];
    let c1 = [m[4], m[5], m[6]];
    let c2 = [m[8], m[9], m[10]];
    let n0 = cross3(c1, c2);
    let n1 = cross3(c2, c0);
    let n2 = cross3(c0, c1);
    let det = c0[0] * n0[0] + c0[1] * n0[1] + c0[2] * n0[2];
    let sign = if det < 0.0 { -1.0 } else { 1.0 };
    let out = [
        (n0[0] * n[0] + n1[0] * n[1] + n2[0] * n[2]) * sign,
        (n0[1] * n[0] + n1[1] * n[1] + n2[1] * n[2]) * sign,
        (n0[2] * n[0] + n1[2] * n[1] + n2[2] * n[2]) * sign,
    ];
    normalize3(out).unwrap_or([0.0, 1.0, 0.0])
}

/// Evaluates skinning matrices (`joint_world * inverse_bind`) for `skin_idx`
/// given world matrices for all model nodes.
pub fn skin_matrices(model: &Model, skin_idx: usize, worlds: &[Matrix]) -> Vec<Matrix> {
    let Some(skin) = model.skins.get(skin_idx) else {
        return Vec::new();
    };
    skin.joints
        .iter()
        .zip(&skin.inverse_bind_matrices)
        .map(|(&joint, inv_bind)| {
            let w = worlds.get(joint).copied().unwrap_or(math::IDENTITY);
            math::multiply(&w, inv_bind)
        })
        .collect()
}

/// Bakes one primitive (optionally deformed by `skinning` joint matrices) into
/// interleaved 48-byte `PbrVertex` + `u32` index streams, checking budgets
/// before allocating.
pub fn bake_primitive_with_skin(
    prim: &Primitive,
    skinning: Option<&[Matrix]>,
    remaining_vertices: usize,
    remaining_indices: usize,
) -> Result<(Vec<PbrVertex>, Vec<u32>, [f32; 3]), ReadError> {
    let positions = &prim.positions;
    let uv0 = prim.tex_coords.first();
    let colors = prim.colors.as_deref();

    let (need_verts, need_indices) = if prim.normals.is_some() {
        (positions.len(), prim.indices.len())
    } else {
        let tri_verts = (prim.indices.len() / 3).saturating_mul(3);
        (tri_verts, tri_verts)
    };
    if need_verts > remaining_vertices || need_indices > remaining_indices {
        return Err(ReadError::TooLarge);
    }

    let (vertices, indices) = if let Some(normals) = prim.normals.as_deref() {
        let mut verts = Vec::with_capacity(positions.len());
        for (i, &pos) in positions.iter().enumerate() {
            let normal = normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]);
            let (pos, normal) = if let Some(mats) = skinning
                && !prim.influences.is_empty()
            {
                let m = blended_skin_matrix(prim, i, mats);
                (
                    math::transform_point(&m, pos),
                    transform_normal_cofactor(&m, normal),
                )
            } else {
                (pos, normal)
            };
            let uv = uv0.and_then(|u| u.get(i).copied()).unwrap_or([0.0, 0.0]);
            let color = colors
                .and_then(|c| c.get(i).copied())
                .unwrap_or([1.0, 1.0, 1.0, 1.0]);
            verts.push(PbrVertex {
                position: pos,
                normal,
                uv,
                color,
            });
        }
        (verts, prim.indices.to_vec())
    } else {
        // Synthesize flat triangle normals for un-normalled meshes (after optional skinning).
        let tri_count = prim.indices.len() / 3;
        let mut verts = Vec::with_capacity(tri_count * 3);
        let mut idxs = Vec::with_capacity(tri_count * 3);
        let pos_of = |vi: usize| -> Option<[f32; 3]> {
            let p = *positions.get(vi)?;
            if let Some(mats) = skinning
                && !prim.influences.is_empty()
            {
                let m = blended_skin_matrix(prim, vi, mats);
                Some(math::transform_point(&m, p))
            } else {
                Some(p)
            }
        };
        for t in 0..tri_count {
            let i0 = prim.indices[t * 3] as usize;
            let i1 = prim.indices[t * 3 + 1] as usize;
            let i2 = prim.indices[t * 3 + 2] as usize;
            let (Some(p0), Some(p1), Some(p2)) = (pos_of(i0), pos_of(i1), pos_of(i2)) else {
                continue;
            };
            let e1 = [p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]];
            let e2 = [p2[0] - p0[0], p2[1] - p0[1], p2[2] - p0[2]];
            // Scale edges before taking the cross product so sub-millimeter meshes
            // produce accurate unit normals instead of falling back to +Y.
            let max_edge = e1
                .iter()
                .chain(e2.iter())
                .fold(0.0f32, |acc, v| acc.max(v.abs()));
            let n = if max_edge > 1e-20 {
                let inv = 1.0 / max_edge;
                let s1 = [e1[0] * inv, e1[1] * inv, e1[2] * inv];
                let s2 = [e2[0] * inv, e2[1] * inv, e2[2] * inv];
                normalize3(cross3(s1, s2)).unwrap_or([0.0, 1.0, 0.0])
            } else {
                [0.0, 1.0, 0.0]
            };
            for (vi, pos) in [(i0, p0), (i1, p1), (i2, p2)] {
                let uv = uv0.and_then(|u| u.get(vi).copied()).unwrap_or([0.0, 0.0]);
                let color = colors
                    .and_then(|c| c.get(vi).copied())
                    .unwrap_or([1.0, 1.0, 1.0, 1.0]);
                idxs.push(verts.len() as u32);
                verts.push(PbrVertex {
                    position: pos,
                    normal: n,
                    uv,
                    color,
                });
            }
        }
        (verts, idxs)
    };

    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    for &idx in &indices {
        if let Some(v) = vertices.get(idx as usize) {
            for axis in 0..3 {
                min[axis] = min[axis].min(v.position[axis]);
                max[axis] = max[axis].max(v.position[axis]);
            }
        }
    }
    let local_center = if min[0].is_finite() {
        [
            0.5 * (min[0] + max[0]),
            0.5 * (min[1] + max[1]),
            0.5 * (min[2] + max[2]),
        ]
    } else {
        [0.0, 0.0, 0.0]
    };
    Ok((vertices, indices, local_center))
}

/// Bakes all unique `(mesh, primitive, skin)` geometry streams once under hard
/// vertex/index budgets and creates lightweight per-node [`BakedDraw`] records.
pub fn try_bake_model(model: &Model) -> Result<BakedScene, ReadError> {
    let rest_worlds = if model.skins.is_empty() {
        Vec::new()
    } else {
        model.world_matrices(&model.rest_locals())
    };
    let rest_skins: Vec<Vec<Matrix>> = (0..model.skins.len())
        .map(|s| skin_matrices(model, s, &rest_worlds))
        .collect();

    let mut meshes: Vec<BakedMesh> = Vec::new();
    let mut mesh_cache: HashMap<(usize, usize, Option<usize>), usize> = HashMap::new();
    if model.draws.len() > MAX_BAKED_DRAWS {
        return Err(ReadError::TooLarge);
    }
    let mut draws: Vec<BakedDraw> = Vec::with_capacity(model.draws.len());
    let mut total_vertices = 0usize;
    let mut total_indices = 0usize;
    let mut submitted_indices = 0usize;

    for draw in &model.draws {
        let Some(mesh) = model.meshes.get(draw.mesh) else {
            continue;
        };
        let Some(prim) = mesh.primitives.get(draw.primitive) else {
            continue;
        };
        let key = (draw.mesh, draw.primitive, draw.skin);
        let mesh_index = if let Some(&existing) = mesh_cache.get(&key) {
            existing
        } else {
            let skinning = draw
                .skin
                .and_then(|s| rest_skins.get(s))
                .map(|v| v.as_slice());
            let (vertices, indices, local_center) = bake_primitive_with_skin(
                prim,
                skinning,
                MAX_BAKED_VERTICES.saturating_sub(total_vertices),
                MAX_BAKED_INDICES.saturating_sub(total_indices),
            )?;
            if vertices.is_empty() || indices.is_empty() {
                continue;
            }
            total_vertices += vertices.len();
            total_indices += indices.len();
            let idx = meshes.len();
            meshes.push(BakedMesh {
                mesh: draw.mesh,
                primitive: draw.primitive,
                skin: draw.skin,
                vertices,
                indices,
                local_center,
            });
            mesh_cache.insert(key, idx);
            idx
        };

        submitted_indices = submitted_indices
            .checked_add(meshes[mesh_index].indices.len())
            .filter(|&n| n <= MAX_SUBMITTED_INDICES)
            .ok_or(ReadError::TooLarge)?;

        let mat = draw
            .material
            .and_then(|idx| model.materials.get(idx))
            .unwrap_or(&DEFAULT_MATERIAL);
        let (alpha_mode, alpha_cutoff, alpha_blend) = match mat.alpha_mode {
            AlphaMode::Opaque => (0u8, 0.0, false),
            AlphaMode::Mask { cutoff } => (1u8, cutoff, false),
            AlphaMode::Blend => (2u8, 0.0, true),
        };
        let (base_uv_xform, base_rot) = uv_xform_and_rot(mat.base_color_texture);
        let (mr_uv_xform, mr_rot) = uv_xform_and_rot(mat.metallic_roughness_texture);
        let (emissive_uv_xform, em_rot) = uv_xform_and_rot(mat.emissive_texture);
        draws.push(BakedDraw {
            mesh_index,
            node: draw.node,
            skin: draw.skin,
            world: draw.world,
            mirrored: draw.mirrored,
            base_color: mat.base_color_factor,
            emissive: mat.emissive_factor,
            metallic: mat.metallic_factor,
            roughness: mat.roughness_factor,
            alpha_mode,
            alpha_cutoff,
            alpha_blend,
            double_sided: mat.double_sided,
            base_color_texture: mat.base_color_texture.map(|t| t.texture),
            metallic_roughness_texture: mat.metallic_roughness_texture.map(|t| t.texture),
            emissive_texture: mat.emissive_texture.map(|t| t.texture),
            base_uv_xform,
            mr_uv_xform,
            emissive_uv_xform,
            uv_rotations: [base_rot, mr_rot, em_rot, 0.0],
        });
    }

    let (center, radius) = if model.bounds.is_empty() {
        ([0.0, 0.0, 0.0], 1.0)
    } else {
        let min = model.bounds.min;
        let max = model.bounds.max;
        let c = [
            0.5 * (min[0] + max[0]),
            0.5 * (min[1] + max[1]),
            0.5 * (min[2] + max[2]),
        ];
        let ext = [
            0.5 * (max[0] - min[0]),
            0.5 * (max[1] - min[1]),
            0.5 * (max[2] - min[2]),
        ];
        let r = (ext[0] * ext[0] + ext[1] * ext[1] + ext[2] * ext[2])
            .sqrt()
            .max(1e-4);
        (c, r)
    };
    let norm_scale = 1.0 / radius;

    Ok(BakedScene {
        meshes,
        draws,
        center,
        radius,
        norm_scale,
    })
}

/// Computes right-handed perspective `view_proj` (WebGPU/Metal `[0, 1]` Z depth)
/// and camera world eye position for an orbit camera targeting the origin.
pub fn orbit_camera_view_proj(
    yaw_deg: f32,
    pitch_deg: f32,
    distance: f32,
    fov_deg: f32,
    aspect: f32,
) -> (Matrix, [f32; 3]) {
    let yaw = yaw_deg.to_radians();
    let pitch = pitch_deg.clamp(-85.0, 85.0).to_radians();
    let dist = distance.clamp(0.25, 100.0);
    let eye = [
        dist * pitch.cos() * yaw.sin(),
        dist * pitch.sin(),
        dist * pitch.cos() * yaw.cos(),
    ];

    let view = look_at(eye, [0.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let proj = perspective_zo(
        fov_deg.clamp(10.0, 120.0).to_radians(),
        aspect.max(0.01),
        (dist * 0.02).max(0.05),
        (dist * 10.0).max(20.0),
    );
    (math::multiply(&proj, &view), eye)
}

fn look_at(eye: [f32; 3], target: [f32; 3], up: [f32; 3]) -> Matrix {
    let f = normalize3([target[0] - eye[0], target[1] - eye[1], target[2] - eye[2]])
        .unwrap_or([0.0, 0.0, -1.0]);
    let s = normalize3(cross3(f, up)).unwrap_or([1.0, 0.0, 0.0]);
    let u = cross3(s, f);
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    [
        s[0],
        u[0],
        -f[0],
        0.0, // col 0
        s[1],
        u[1],
        -f[1],
        0.0, // col 1
        s[2],
        u[2],
        -f[2],
        0.0, // col 2
        -dot(s, eye),
        -dot(u, eye),
        dot(f, eye),
        1.0, // col 3
    ]
}

fn perspective_zo(fov_y: f32, aspect: f32, near: f32, far: f32) -> Matrix {
    let f = 1.0 / (0.5 * fov_y).tan();
    let nf = 1.0 / (near - far);
    [
        f / aspect,
        0.0,
        0.0,
        0.0, // col 0
        0.0,
        f,
        0.0,
        0.0, // col 1
        0.0,
        0.0,
        far * nf,
        -1.0, // col 2
        0.0,
        0.0,
        far * near * nf,
        0.0, // col 3
    ]
}

/// Studio environment rig colors: `(key_rgba, fill_rgba, rim_rgba)`.
pub fn environment_rig(preset: u8) -> ([f32; 4], [f32; 4], [f32; 4]) {
    match preset {
        1 => (
            // Warm
            [1.0, 0.90, 0.78, 3.0],
            [0.95, 0.72, 0.55, 1.2],
            [1.0, 0.85, 0.70, 1.5],
        ),
        2 => (
            // Cool
            [0.85, 0.93, 1.0, 3.0],
            [0.65, 0.80, 1.0, 1.3],
            [0.75, 0.90, 1.0, 1.6],
        ),
        3 => (
            // Dark
            [0.95, 0.97, 1.0, 2.2],
            [0.35, 0.42, 0.58, 0.5],
            [0.65, 0.80, 1.0, 1.8],
        ),
        _ => (
            // Studio (default)
            [1.0, 0.98, 0.95, 3.0],
            [0.82, 0.88, 0.98, 1.2],
            [0.92, 0.96, 1.0, 1.4],
        ),
    }
}

/// Packs `ModelGlobals` (304 bytes = 76 f32s, 16-byte aligned) matching
/// `model3d_pbr.wgsl`.
#[allow(clippy::too_many_arguments)]
pub fn pack_model_globals_ubo(
    view_proj: &Matrix,
    model: &Matrix,
    camera_pos: [f32; 3],
    exposure: f32,
    base_color: [f32; 4],
    emissive: [f32; 3],
    metallic: f32,
    roughness: f32,
    alpha_mode: u8,
    alpha_cutoff: f32,
    tone_mapping: u8,
    environment_preset: u8,
    base_uv_xform: [f32; 4],
    mr_uv_xform: [f32; 4],
    emissive_uv_xform: [f32; 4],
    uv_rotations: [f32; 4],
) -> [u8; MODEL3D_UBO_BYTE_SIZE] {
    let (key, fill, rim) = environment_rig(environment_preset);
    let mut floats = [0.0f32; 76];
    floats[0..16].copy_from_slice(view_proj);
    floats[16..32].copy_from_slice(model);
    floats[32..36].copy_from_slice(&[camera_pos[0], camera_pos[1], camera_pos[2], exposure]);
    floats[36..40].copy_from_slice(&base_color);
    floats[40..44].copy_from_slice(&[emissive[0], emissive[1], emissive[2], metallic]);
    floats[44..48].copy_from_slice(&[
        roughness,
        alpha_cutoff,
        f32::from(tone_mapping),
        f32::from(alpha_mode),
    ]);
    floats[48..52].copy_from_slice(&key);
    floats[52..56].copy_from_slice(&fill);
    floats[56..60].copy_from_slice(&rim);
    floats[60..64].copy_from_slice(&base_uv_xform);
    floats[64..68].copy_from_slice(&mr_uv_xform);
    floats[68..72].copy_from_slice(&emissive_uv_xform);
    floats[72..76].copy_from_slice(&uv_rotations);

    let mut bytes = [0u8; MODEL3D_UBO_BYTE_SIZE];
    for (i, f) in floats.iter().enumerate() {
        bytes[i * 4..(i + 1) * 4].copy_from_slice(&f.to_le_bytes());
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bakes_unnormalled_triangle_with_flat_normals_and_unit_framing() {
        let mut bin = Vec::new();
        for f in [0.0f32, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 2.0, 0.0] {
            bin.extend_from_slice(&f.to_le_bytes());
        }
        let json_str = format!(
            r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[2,2,0]}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}}}}]}}],"nodes":[{{"mesh":0}}],"scenes":[{{"nodes":[0]}}],"scene":0}}"#,
            bin.len()
        );
        let mut json = json_str.into_bytes();
        while json.len() % 4 != 0 {
            json.push(b' ');
        }
        let total = 12 + 8 + json.len() + 8 + bin.len();
        let mut glb = Vec::with_capacity(total);
        glb.extend_from_slice(b"glTF");
        glb.extend_from_slice(&2u32.to_le_bytes());
        glb.extend_from_slice(&(total as u32).to_le_bytes());
        glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
        glb.extend_from_slice(&json);
        glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x004E_4942u32.to_le_bytes());
        glb.extend_from_slice(&bin);

        let model = crate::read(&glb).expect("read glb");
        let baked = try_bake_model(&model).expect("bake model");
        assert_eq!(baked.meshes.len(), 1);
        assert_eq!(baked.draws.len(), 1);
        let m = &baked.meshes[0];
        let d = &baked.draws[0];
        assert_eq!(m.vertices.len(), 3);
        assert_eq!(m.indices, vec![0, 1, 2]);
        assert!((m.vertices[0].normal[2] - 1.0).abs() < 1e-4);
        assert!((baked.center[0] - 1.0).abs() < 1e-4);
        assert!((baked.center[1] - 1.0).abs() < 1e-4);
        assert!(baked.norm_scale > 0.0);

        let (vp, eye) = orbit_camera_view_proj(0.0, 0.0, 2.5, 35.0, 1.0);
        assert!((eye[2] - 2.5).abs() < 1e-4);
        let ubo = pack_model_globals_ubo(
            &vp,
            &baked.normalization_matrix(),
            eye,
            1.0,
            d.base_color,
            d.emissive,
            d.metallic,
            d.roughness,
            d.alpha_mode,
            d.alpha_cutoff,
            0,
            0,
            d.base_uv_xform,
            d.mr_uv_xform,
            d.emissive_uv_xform,
            d.uv_rotations,
        );
        assert_eq!(ubo.len(), MODEL3D_UBO_BYTE_SIZE);
    }

    #[test]
    fn submillimeter_unnormalled_triangle_keeps_accurate_flat_normal() {
        let mut bin = Vec::new();
        // 1e-4 meter triangle lying in XY plane -> true normal is (0, 0, +1), NOT fallback (0, +1, 0).
        for f in [0.0f32, 0.0, 0.0, 1e-4, 0.0, 0.0, 0.0, 1e-4, 0.0] {
            bin.extend_from_slice(&f.to_le_bytes());
        }
        let json_str = format!(
            r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[0.0001,0.0001,0]}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}}}}]}}],"nodes":[{{"mesh":0}}],"scenes":[{{"nodes":[0]}}],"scene":0}}"#,
            bin.len()
        );
        let mut json = json_str.into_bytes();
        while json.len() % 4 != 0 {
            json.push(b' ');
        }
        let total = 12 + 8 + json.len() + 8 + bin.len();
        let mut glb = Vec::with_capacity(total);
        glb.extend_from_slice(b"glTF");
        glb.extend_from_slice(&2u32.to_le_bytes());
        glb.extend_from_slice(&(total as u32).to_le_bytes());
        glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
        glb.extend_from_slice(&json);
        glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x004E_4942u32.to_le_bytes());
        glb.extend_from_slice(&bin);

        let model = crate::read(&glb).expect("read small glb");
        let baked = try_bake_model(&model).expect("bake small glb");
        let n = baked.meshes[0].vertices[0].normal;
        assert!(
            (n[2] - 1.0).abs() < 1e-4 && n[1].abs() < 1e-4,
            "expected +Z flat normal for sub-millimeter triangle, got {n:?}"
        );
    }

    #[test]
    fn shares_baked_mesh_across_instanced_nodes() {
        let mut bin = Vec::new();
        for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
            bin.extend_from_slice(&f.to_le_bytes());
        }
        let json_str = format!(
            r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}}}}]}}],"nodes":[{{"mesh":0}},{{"mesh":0,"translation":[5,0,0]}},{{"mesh":0,"scale":[-1,1,1]}}],"scenes":[{{"nodes":[0,1,2]}}],"scene":0}}"#,
            bin.len()
        );
        let mut json = json_str.into_bytes();
        while json.len() % 4 != 0 {
            json.push(b' ');
        }
        let total = 12 + 8 + json.len() + 8 + bin.len();
        let mut glb = Vec::with_capacity(total);
        glb.extend_from_slice(b"glTF");
        glb.extend_from_slice(&2u32.to_le_bytes());
        glb.extend_from_slice(&(total as u32).to_le_bytes());
        glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
        glb.extend_from_slice(&json);
        glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x004E_4942u32.to_le_bytes());
        glb.extend_from_slice(&bin);

        let model = crate::read(&glb).expect("read glb");
        let baked = try_bake_model(&model).expect("bake model");
        assert_eq!(
            baked.meshes.len(),
            1,
            "instanced nodes share one baked mesh"
        );
        assert_eq!(baked.draws.len(), 3, "each node emits one draw record");
        assert!(!baked.draws[0].mirrored);
        assert!(baked.draws[2].mirrored);
    }

    #[test]
    fn frames_indexed_mesh_using_only_referenced_vertices() {
        // Position buffer has an unused outlier at (1000, 1000, 1000) at index 3,
        // while indices only reference 0, 1, 2.
        let mut bin = Vec::new();
        for f in [
            0.0f32, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 2.0, 0.0, 1000.0, 1000.0, 1000.0,
        ] {
            bin.extend_from_slice(&f.to_le_bytes());
        }
        for idx in [0u16, 1, 2, 0] {
            bin.extend_from_slice(&idx.to_le_bytes());
        }
        let json_str = format!(
            r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":48}},{{"buffer":0,"byteOffset":48,"byteLength":6}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":4,"type":"VEC3"}},{{"bufferView":1,"componentType":5123,"count":3,"type":"SCALAR"}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"indices":1}}]}}],"nodes":[{{"mesh":0}}],"scenes":[{{"nodes":[0]}}],"scene":0}}"#,
            bin.len()
        );
        let mut json = json_str.into_bytes();
        while json.len() % 4 != 0 {
            json.push(b' ');
        }
        let total = 12 + 8 + json.len() + 8 + bin.len();
        let mut glb = Vec::with_capacity(total);
        glb.extend_from_slice(b"glTF");
        glb.extend_from_slice(&2u32.to_le_bytes());
        glb.extend_from_slice(&(total as u32).to_le_bytes());
        glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
        glb.extend_from_slice(&json);
        glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x004E_4942u32.to_le_bytes());
        glb.extend_from_slice(&bin);

        let model = crate::read(&glb).expect("read glb");
        assert_eq!(model.bounds.min, [0.0, 0.0, 0.0]);
        assert_eq!(model.bounds.max, [2.0, 2.0, 0.0]);
    }
}
