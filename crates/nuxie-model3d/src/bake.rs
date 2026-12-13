//! Pure-Rust PBR mesh baking, unit-sphere framing, orbit camera matrices, and
//! studio lighting uniform packing for native `<model3d>` rendering.

use std::cmp::Ordering;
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
/// Hard ceiling on aggregate decoded straight-alpha RGBA8 texture bytes per model.
pub const MAX_DECODED_TEXTURE_BYTES: usize = 64 * 1024 * 1024;
/// Size in bytes of the packed `ModelGlobals` UBO (`model3d_pbr.wgsl`).
pub const MODEL3D_UBO_BYTE_SIZE: usize = 368;

/// Interleaved PBR vertex (56 bytes = 14 f32s) matching `model3d_pbr.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PbrVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub color: [f32; 4],
    pub uv1: [f32; 2],
}

impl PbrVertex {
    pub const STRIDE_BYTES: usize = 56;

    pub fn to_le_bytes(&self) -> [u8; 56] {
        let mut out = [0u8; 56];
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
            self.uv1[0],
            self.uv1[1],
        ];
        for (i, f) in floats.iter().enumerate() {
            out[i * 4..(i + 1) * 4].copy_from_slice(&f.to_le_bytes());
        }
        out
    }
}

/// Straight-alpha RGBA8 image decoded once per unique glTF image index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedTextureImage {
    pub width: u32,
    pub height: u32,
    /// Tightly-packed straight-alpha RGBA8 pixels (`width * height * 4` bytes).
    pub pixels: Vec<u8>,
}

/// Decodes every unique image in `model.images` into straight-alpha RGBA8
/// pixels under `max_total_bytes`.
///
/// Images are already deduplicated by glTF image index in `model.images`; this
/// decodes each unique image once and rejects models whose aggregate decoded
/// texture footprint exceeds `max_total_bytes` with [`ReadError::TooLarge`].
pub fn decode_model_images(
    model: &Model,
    max_total_bytes: usize,
) -> Result<Vec<Option<DecodedTextureImage>>, ReadError> {
    let mut remaining = max_total_bytes;
    let mut out = Vec::with_capacity(model.images.len());
    for img in &model.images {
        if img.bytes.is_empty() {
            out.push(None);
            continue;
        }
        if let Some(dims) = nuxie_image_codec::peek_png_or_jpeg_dimensions(&img.bytes) {
            let needed = usize::try_from(dims.width)
                .ok()
                .and_then(|w| {
                    usize::try_from(dims.height)
                        .ok()
                        .and_then(|h| w.checked_mul(h)?.checked_mul(4))
                })
                .ok_or(ReadError::TooLarge)?;
            if dims.width == 0
                || dims.height == 0
                || dims.width > nuxie_image_codec::MAX_IMAGE_DIMENSION
                || dims.height > nuxie_image_codec::MAX_IMAGE_DIMENSION
                || needed > remaining
            {
                return Err(ReadError::TooLarge);
            }
        }
        match nuxie_image_codec::decode_straight_rgba_with_limit(&img.bytes, remaining) {
            Some(decoded) => {
                remaining = remaining
                    .checked_sub(decoded.pixels.len())
                    .ok_or(ReadError::TooLarge)?;
                out.push(Some(DecodedTextureImage {
                    width: decoded.width,
                    height: decoded.height,
                    pixels: decoded.pixels,
                }));
            }
            None => {
                // Corrupt/truncated image bytes that did not violate size limits
                // degrade gracefully to the slot's default fallback texture.
                out.push(None);
            }
        }
    }
    Ok(out)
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
    pub normal_scale: f32,
    pub occlusion_strength: f32,
    /// `0` = Opaque, `1` = Mask, `2` = Blend.
    pub alpha_mode: u8,
    pub alpha_cutoff: f32,
    pub alpha_blend: bool,
    pub double_sided: bool,
    pub base_color_texture: Option<usize>,
    pub metallic_roughness_texture: Option<usize>,
    pub emissive_texture: Option<usize>,
    pub normal_texture: Option<usize>,
    pub occlusion_texture: Option<usize>,
    /// `[offset.x, offset.y, scale.x, scale.y]` for `baseColorTexture`.
    pub base_uv_xform: [f32; 4],
    /// `[offset.x, offset.y, scale.x, scale.y]` for `metallicRoughnessTexture`.
    pub mr_uv_xform: [f32; 4],
    /// `[offset.x, offset.y, scale.x, scale.y]` for `emissiveTexture`.
    pub emissive_uv_xform: [f32; 4],
    /// `[offset.x, offset.y, scale.x, scale.y]` for `normalTexture`.
    pub normal_uv_xform: [f32; 4],
    /// `[offset.x, offset.y, scale.x, scale.y]` for `occlusionTexture`.
    pub occlusion_uv_xform: [f32; 4],
    /// `[base_rot, mr_rot, emissive_rot, normal_rot]`.
    pub uv_rotations: [f32; 4],
    /// UV rotation (radians) for `occlusionTexture`.
    pub occlusion_uv_rotation: f32,
    /// UV set index (`0` = `TEXCOORD_0`, `1` = `TEXCOORD_1`) per texture slot.
    pub base_tex_coord: u32,
    pub mr_tex_coord: u32,
    pub emissive_tex_coord: u32,
    pub normal_tex_coord: u32,
    pub occlusion_tex_coord: u32,
}

fn uv_xform_and_rot(tex: Option<TextureRef>) -> ([f32; 4], f32, u32) {
    let tc = tex.map_or(0, |t| t.tex_coord);
    match tex.and_then(|t| t.transform) {
        Some(t) => (
            [t.offset[0], t.offset[1], t.scale[0], t.scale[1]],
            t.rotation,
            tc,
        ),
        None => ([0.0, 0.0, 1.0, 1.0], 0.0, tc),
    }
}

/// Whole baked scene with shared unique meshes, deduplicated decoded images,
/// per-node draws, and auto-framing center/radius normalization.
#[derive(Clone, Debug)]
pub struct BakedScene {
    pub meshes: Vec<BakedMesh>,
    pub images: Vec<Option<DecodedTextureImage>>,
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
/// interleaved 56-byte `PbrVertex` + `u32` index streams, checking budgets
/// before allocating.
pub fn bake_primitive_with_skin(
    prim: &Primitive,
    skinning: Option<&[Matrix]>,
    remaining_vertices: usize,
    remaining_indices: usize,
) -> Result<(Vec<PbrVertex>, Vec<u32>, [f32; 3]), ReadError> {
    let positions = &prim.positions;
    let uv0 = prim.tex_coords.first();
    let uv1_set = prim.tex_coords.get(1);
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
            let uv1 = uv1_set.and_then(|u| u.get(i).copied()).unwrap_or(uv);
            let color = colors
                .and_then(|c| c.get(i).copied())
                .unwrap_or([1.0, 1.0, 1.0, 1.0]);
            verts.push(PbrVertex {
                position: pos,
                normal,
                uv,
                color,
                uv1,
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
                let uv1 = uv1_set.and_then(|u| u.get(vi).copied()).unwrap_or(uv);
                let color = colors
                    .and_then(|c| c.get(vi).copied())
                    .unwrap_or([1.0, 1.0, 1.0, 1.0]);
                idxs.push(verts.len() as u32);
                verts.push(PbrVertex {
                    position: pos,
                    normal: n,
                    uv,
                    color,
                    uv1,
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

/// Bakes all unique `(mesh, primitive, skin)` geometry streams and decodes all
/// unique model images once under hard vertex/index/texture-memory budgets,
/// producing lightweight per-node [`BakedDraw`] records.
pub fn try_bake_model(model: &Model) -> Result<BakedScene, ReadError> {
    try_bake_model_with_texture_budget(model, MAX_DECODED_TEXTURE_BYTES)
}

/// Same as [`try_bake_model`] with a caller-specified decoded texture byte budget.
pub fn try_bake_model_with_texture_budget(
    model: &Model,
    max_decoded_texture_bytes: usize,
) -> Result<BakedScene, ReadError> {
    let images = decode_model_images(model, max_decoded_texture_bytes)?;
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
        let (base_uv_xform, base_rot, base_tex_coord) = uv_xform_and_rot(mat.base_color_texture);
        let (mr_uv_xform, mr_rot, mr_tex_coord) = uv_xform_and_rot(mat.metallic_roughness_texture);
        let (emissive_uv_xform, em_rot, emissive_tex_coord) =
            uv_xform_and_rot(mat.emissive_texture);
        let (normal_uv_xform, normal_rot, normal_tex_coord) = uv_xform_and_rot(mat.normal_texture);
        let (occlusion_uv_xform, occlusion_uv_rotation, occlusion_tex_coord) =
            uv_xform_and_rot(mat.occlusion_texture);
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
            normal_scale: mat.normal_scale,
            occlusion_strength: mat.occlusion_strength,
            alpha_mode,
            alpha_cutoff,
            alpha_blend,
            double_sided: mat.double_sided,
            base_color_texture: mat.base_color_texture.map(|t| t.texture),
            metallic_roughness_texture: mat.metallic_roughness_texture.map(|t| t.texture),
            emissive_texture: mat.emissive_texture.map(|t| t.texture),
            normal_texture: mat.normal_texture.map(|t| t.texture),
            occlusion_texture: mat.occlusion_texture.map(|t| t.texture),
            base_uv_xform,
            mr_uv_xform,
            emissive_uv_xform,
            normal_uv_xform,
            occlusion_uv_xform,
            uv_rotations: [base_rot, mr_rot, em_rot, normal_rot],
            occlusion_uv_rotation,
            base_tex_coord,
            mr_tex_coord,
            emissive_tex_coord,
            normal_tex_coord,
            occlusion_tex_coord,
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
        images,
        draws,
        center,
        radius,
        norm_scale,
    })
}

/// Computes right-handed `view`, perspective `view_proj` (WebGPU/Metal `[0, 1]`
/// Z depth), and camera world eye position for an orbit camera targeting the origin.
pub fn orbit_camera_matrices(
    yaw_deg: f32,
    pitch_deg: f32,
    distance: f32,
    fov_deg: f32,
    aspect: f32,
) -> (Matrix, Matrix, [f32; 3]) {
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
    (view, math::multiply(&proj, &view), eye)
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
    let (_view, view_proj, eye) =
        orbit_camera_matrices(yaw_deg, pitch_deg, distance, fov_deg, aspect);
    (view_proj, eye)
}

/// Computes positive view-space Z depth (`-view_z`) of a world-space point
/// under a right-handed view matrix (camera looks down `-Z`). Larger values
/// are farther from the camera.
pub fn view_space_depth(view: &Matrix, world_pos: [f32; 3]) -> f32 {
    let view_z =
        view[2] * world_pos[0] + view[6] * world_pos[1] + view[10] * world_pos[2] + view[14];
    -view_z
}

/// One ordered draw entry produced by [`build_draw_list`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OrderedDraw {
    /// Index into [`BakedScene::draws`].
    pub draw_index: usize,
    /// Positive view-space Z depth (`-view_z`); larger values are farther from camera.
    pub view_depth: f32,
}

/// Orders baked draws for rendering: all `Opaque` and `Mask` draws first
/// (preserving scene order), followed by `AlphaMode::Blend` draws sorted
/// back-to-front by view-space Z depth (largest `-view_z` first).
pub fn build_draw_list(
    scene: &BakedScene,
    view: &Matrix,
    world_overrides: Option<&[Matrix]>,
) -> Vec<OrderedDraw> {
    let norm_mat = scene.normalization_matrix();
    let mut ordered: Vec<OrderedDraw> = scene
        .draws
        .iter()
        .enumerate()
        .map(|(draw_index, draw)| {
            let raw_world = if draw.skin.is_some() {
                math::IDENTITY
            } else {
                world_overrides
                    .and_then(|worlds| worlds.get(draw.node).copied())
                    .unwrap_or(draw.world)
            };
            let model_mat = math::multiply(&norm_mat, &raw_world);
            let local_center = scene
                .meshes
                .get(draw.mesh_index)
                .map_or([0.0, 0.0, 0.0], |m| m.local_center);
            let world_center = math::transform_point(&model_mat, local_center);
            OrderedDraw {
                draw_index,
                view_depth: view_space_depth(view, world_center),
            }
        })
        .collect();
    ordered.sort_by(|a, b| {
        let da = &scene.draws[a.draw_index];
        let db = &scene.draws[b.draw_index];
        match da.alpha_blend.cmp(&db.alpha_blend) {
            Ordering::Equal if da.alpha_blend => b.view_depth.total_cmp(&a.view_depth),
            other => other,
        }
    });
    ordered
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

fn tex_coord_flag(tc: u32) -> f32 {
    if tc == 1 { 1.0 } else { 0.0 }
}

/// Packs `ModelGlobals` (368 bytes = 92 f32s, 16-byte aligned) matching
/// `model3d_pbr.wgsl` directly from a [`BakedDraw`].
#[allow(clippy::too_many_arguments)]
pub fn pack_draw_globals_ubo(
    draw: &BakedDraw,
    view_proj: &Matrix,
    model: &Matrix,
    camera_pos: [f32; 3],
    exposure: f32,
    tone_mapping: u8,
    environment_preset: u8,
) -> [u8; MODEL3D_UBO_BYTE_SIZE] {
    let effective_normal_scale = if draw.normal_texture.is_some() {
        draw.normal_scale
    } else {
        0.0
    };
    let effective_occlusion_strength = if draw.occlusion_texture.is_some() {
        draw.occlusion_strength
    } else {
        0.0
    };
    pack_model_globals_ubo(
        view_proj,
        model,
        camera_pos,
        exposure,
        draw.base_color,
        draw.emissive,
        draw.metallic,
        draw.roughness,
        draw.alpha_mode,
        draw.alpha_cutoff,
        tone_mapping,
        environment_preset,
        draw.base_uv_xform,
        draw.mr_uv_xform,
        draw.emissive_uv_xform,
        draw.normal_uv_xform,
        draw.occlusion_uv_xform,
        draw.uv_rotations,
        [
            draw.occlusion_uv_rotation,
            effective_normal_scale,
            effective_occlusion_strength,
            tex_coord_flag(draw.occlusion_tex_coord),
        ],
        [
            tex_coord_flag(draw.base_tex_coord),
            tex_coord_flag(draw.mr_tex_coord),
            tex_coord_flag(draw.emissive_tex_coord),
            tex_coord_flag(draw.normal_tex_coord),
        ],
    )
}

/// Packs `ModelGlobals` (368 bytes = 92 f32s, 16-byte aligned) matching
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
    normal_uv_xform: [f32; 4],
    occlusion_uv_xform: [f32; 4],
    uv_rotations: [f32; 4],
    pbr_extra: [f32; 4],
    uv_sets: [f32; 4],
) -> [u8; MODEL3D_UBO_BYTE_SIZE] {
    let (key, fill, rim) = environment_rig(environment_preset);
    let mut floats = [0.0f32; 92];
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
    floats[72..76].copy_from_slice(&normal_uv_xform);
    floats[76..80].copy_from_slice(&occlusion_uv_xform);
    floats[80..84].copy_from_slice(&uv_rotations);
    floats[84..88].copy_from_slice(&pbr_extra);
    floats[88..92].copy_from_slice(&uv_sets);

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
        let ubo = pack_draw_globals_ubo(d, &vp, &baked.normalization_matrix(), eye, 1.0, 0, 0);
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

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in data {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = if (crc & 1) != 0 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }

    fn png_chunk(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(12 + payload.len());
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(payload);
        let mut crc_input = Vec::with_capacity(4 + payload.len());
        crc_input.extend_from_slice(kind);
        crc_input.extend_from_slice(payload);
        out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
        out
    }

    /// Encodes a valid uncompressed-DEFLATE RGBA8 PNG (for small test textures).
    fn encode_rgba_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
        assert_eq!(rgba.len(), (width as usize) * (height as usize) * 4);
        let mut raw = Vec::with_capacity((height as usize) * (1 + (width as usize) * 4));
        let row_len = (width as usize) * 4;
        for y in 0..height as usize {
            raw.push(0); // filter = None
            raw.extend_from_slice(&rgba[y * row_len..(y + 1) * row_len]);
        }
        assert!(raw.len() <= u16::MAX as usize);
        let mut zlib = Vec::with_capacity(2 + 5 + raw.len() + 4);
        zlib.extend_from_slice(&[0x78, 0x01]); // zlib header (no compression)
        zlib.push(0x01); // BFINAL=1, BTYPE=00 (stored)
        let len = raw.len() as u16;
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(&raw);
        let (mut s1, mut s2) = (1u32, 0u32);
        for &b in &raw {
            s1 = (s1 + u32::from(b)) % 65_521;
            s2 = (s2 + s1) % 65_521;
        }
        zlib.extend_from_slice(&((s2 << 16) | s1).to_be_bytes());

        let mut ihdr = Vec::with_capacity(13);
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit RGBA

        let mut png = Vec::new();
        png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        png.extend_from_slice(&png_chunk(b"IHDR", &ihdr));
        png.extend_from_slice(&png_chunk(b"IDAT", &zlib));
        png.extend_from_slice(&png_chunk(b"IEND", &[]));
        png
    }

    fn wrap_glb(json_str: &str, bin: &[u8]) -> Vec<u8> {
        let mut json = json_str.as_bytes().to_vec();
        while !json.len().is_multiple_of(4) {
            json.push(b' ');
        }
        let mut bin_padded = bin.to_vec();
        while !bin_padded.len().is_multiple_of(4) {
            bin_padded.push(0);
        }
        let total = 12 + 8 + json.len() + 8 + bin_padded.len();
        let mut glb = Vec::with_capacity(total);
        glb.extend_from_slice(b"glTF");
        glb.extend_from_slice(&2u32.to_le_bytes());
        glb.extend_from_slice(&(total as u32).to_le_bytes());
        glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
        glb.extend_from_slice(&json);
        glb.extend_from_slice(&(bin_padded.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x004E_4942u32.to_le_bytes());
        glb.extend_from_slice(&bin_padded);
        glb
    }

    fn read_ubo_f32(ubo: &[u8; MODEL3D_UBO_BYTE_SIZE], float_idx: usize) -> f32 {
        let start = float_idx * 4;
        f32::from_le_bytes([ubo[start], ubo[start + 1], ubo[start + 2], ubo[start + 3]])
    }

    #[test]
    fn parses_normal_occlusion_texcoord1_and_packs_ubo() {
        // Positions (3 * vec3 = 36 B), TEXCOORD_0 (3 * vec2 = 24 B), TEXCOORD_1 (3 * vec2 = 24 B)
        let mut bin = Vec::new();
        for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
            bin.extend_from_slice(&f.to_le_bytes());
        }
        let uv0_offset = bin.len();
        for f in [0.0f32, 0.0, 1.0, 0.0, 0.0, 1.0] {
            bin.extend_from_slice(&f.to_le_bytes());
        }
        let uv1_offset = bin.len();
        for f in [0.25f32, 0.5, 0.75, 0.5, 0.25, 0.75] {
            bin.extend_from_slice(&f.to_le_bytes());
        }
        let img0 = encode_rgba_png(1, 1, &[128, 128, 255, 255]);
        let img1 = encode_rgba_png(1, 1, &[200, 200, 200, 255]);
        let img0_offset = bin.len();
        bin.extend_from_slice(&img0);
        let img1_offset = bin.len();
        bin.extend_from_slice(&img1);

        let json_str = format!(
            r#"{{
              "asset":{{"version":"2.0"}},
              "buffers":[{{"byteLength":{}}}],
              "bufferViews":[
                {{"buffer":0,"byteOffset":0,"byteLength":36}},
                {{"buffer":0,"byteOffset":{uv0_offset},"byteLength":24}},
                {{"buffer":0,"byteOffset":{uv1_offset},"byteLength":24}},
                {{"buffer":0,"byteOffset":{img0_offset},"byteLength":{}}},
                {{"buffer":0,"byteOffset":{img1_offset},"byteLength":{}}}
              ],
              "accessors":[
                {{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}},
                {{"bufferView":1,"componentType":5126,"count":3,"type":"VEC2"}},
                {{"bufferView":2,"componentType":5126,"count":3,"type":"VEC2"}}
              ],
              "images":[
                {{"bufferView":3,"mimeType":"image/png"}},
                {{"bufferView":4,"mimeType":"image/png"}}
              ],
              "textures":[{{"source":0}},{{"source":1}}],
              "materials":[{{
                "normalTexture":{{
                  "index":0,
                  "texCoord":1,
                  "scale":1.75,
                  "extensions":{{
                    "KHR_texture_transform":{{"offset":[0.1,0.2],"scale":[2.0,3.0],"rotation":0.5}}
                  }}
                }},
                "occlusionTexture":{{
                  "index":1,
                  "texCoord":1,
                  "strength":0.65,
                  "extensions":{{
                    "KHR_texture_transform":{{"offset":[0.3,0.4],"scale":[0.5,0.5],"rotation":0.25}}
                  }}
                }}
              }}],
              "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0,"TEXCOORD_0":1,"TEXCOORD_1":2}},"material":0}}]}}],
              "nodes":[{{"mesh":0}}],
              "scenes":[{{"nodes":[0]}}],
              "scene":0
            }}"#,
            bin.len(),
            img0.len(),
            img1.len()
        );
        let glb = wrap_glb(&json_str, &bin);
        let model = crate::read(&glb).expect("read glb");
        let baked = try_bake_model(&model).expect("bake model");

        assert_eq!(baked.meshes[0].vertices[0].uv, [0.0, 0.0]);
        assert_eq!(baked.meshes[0].vertices[0].uv1, [0.25, 0.5]);
        assert_eq!(baked.meshes[0].vertices[1].uv1, [0.75, 0.5]);
        assert_eq!(baked.meshes[0].vertices[2].uv1, [0.25, 0.75]);
        assert_eq!(
            baked.meshes[0].vertex_bytes().len(),
            3 * PbrVertex::STRIDE_BYTES
        );

        let d = &baked.draws[0];
        assert_eq!(d.normal_texture, Some(0));
        assert!((d.normal_scale - 1.75).abs() < 1e-6);
        assert_eq!(d.normal_tex_coord, 1);
        assert_eq!(d.normal_uv_xform, [0.1, 0.2, 2.0, 3.0]);
        assert!((d.uv_rotations[3] - 0.5).abs() < 1e-6);

        assert_eq!(d.occlusion_texture, Some(1));
        assert!((d.occlusion_strength - 0.65).abs() < 1e-6);
        assert_eq!(d.occlusion_tex_coord, 1);
        assert_eq!(d.occlusion_uv_xform, [0.3, 0.4, 0.5, 0.5]);
        assert!((d.occlusion_uv_rotation - 0.25).abs() < 1e-6);

        let (vp, eye) = orbit_camera_view_proj(0.0, 0.0, 2.5, 35.0, 1.0);
        let ubo = pack_draw_globals_ubo(d, &vp, &baked.normalization_matrix(), eye, 1.0, 0, 0);
        // Verify packed UBO slots match model3d_pbr.wgsl ModelGlobals layout.
        assert_eq!(read_ubo_f32(&ubo, 72), 0.1); // normal_uv_xform.x
        assert_eq!(read_ubo_f32(&ubo, 75), 3.0); // normal_uv_xform.w
        assert_eq!(read_ubo_f32(&ubo, 76), 0.3); // occlusion_uv_xform.x
        assert_eq!(read_ubo_f32(&ubo, 83), 0.5); // uv_rotations.w (normal_rot)
        assert_eq!(read_ubo_f32(&ubo, 84), 0.25); // pbr_extra.x (occlusion_rot)
        assert_eq!(read_ubo_f32(&ubo, 85), 1.75); // pbr_extra.y (normal_scale)
        assert_eq!(read_ubo_f32(&ubo, 86), 0.65); // pbr_extra.z (occlusion_strength)
        assert_eq!(read_ubo_f32(&ubo, 87), 1.0); // pbr_extra.w (occlusion_tc)
        assert_eq!(read_ubo_f32(&ubo, 88), 0.0); // uv_sets.x (base_tc)
        assert_eq!(read_ubo_f32(&ubo, 91), 1.0); // uv_sets.w (normal_tc)
    }

    #[test]
    fn uv1_falls_back_to_uv0_when_texcoord1_is_absent() {
        let mut bin = Vec::new();
        for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
            bin.extend_from_slice(&f.to_le_bytes());
        }
        let uv0_offset = bin.len();
        for f in [0.1f32, 0.2, 0.3, 0.4, 0.5, 0.6] {
            bin.extend_from_slice(&f.to_le_bytes());
        }
        let json_str = format!(
            r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}},{{"buffer":0,"byteOffset":{uv0_offset},"byteLength":24}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}},{{"bufferView":1,"componentType":5126,"count":3,"type":"VEC2"}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0,"TEXCOORD_0":1}}}}]}}],"nodes":[{{"mesh":0}}],"scenes":[{{"nodes":[0]}}],"scene":0}}"#,
            bin.len()
        );
        let glb = wrap_glb(&json_str, &bin);
        let model = crate::read(&glb).expect("read glb");
        let baked = try_bake_model(&model).expect("bake model");
        for v in &baked.meshes[0].vertices {
            assert_eq!(
                v.uv1, v.uv,
                "uv1 must fall back to uv0 when TEXCOORD_1 is absent"
            );
        }
    }

    #[test]
    fn preserves_straight_alpha_deduplicates_images_and_enforces_texture_budget() {
        let mut bin = Vec::new();
        for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
            bin.extend_from_slice(&f.to_le_bytes());
        }
        // 2x1 straight-alpha PNG: pixel 0 has alpha=128, pixel 1 has alpha=0 with non-zero RGB.
        let straight_pixels = [240u8, 120, 60, 128, 128, 128, 255, 0];
        let png = encode_rgba_png(2, 1, &straight_pixels);
        let png_offset = bin.len();
        bin.extend_from_slice(&png);

        // Two distinct glTF textures (different samplers) sharing the same glTF image index 0.
        let json_str = format!(
            r#"{{
              "asset":{{"version":"2.0"}},
              "buffers":[{{"byteLength":{}}}],
              "bufferViews":[
                {{"buffer":0,"byteOffset":0,"byteLength":36}},
                {{"buffer":0,"byteOffset":{png_offset},"byteLength":{}}}
              ],
              "accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}}],
              "images":[{{"bufferView":1,"mimeType":"image/png"}}],
              "samplers":[
                {{"minFilter":9987,"magFilter":9729}},
                {{"minFilter":9728,"magFilter":9728}}
              ],
              "textures":[
                {{"source":0,"sampler":0}},
                {{"source":0,"sampler":1}}
              ],
              "materials":[{{
                "pbrMetallicRoughness":{{"baseColorTexture":{{"index":0}}}},
                "occlusionTexture":{{"index":1}}
              }}],
              "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"material":0}}]}}],
              "nodes":[{{"mesh":0}}],
              "scenes":[{{"nodes":[0]}}],
              "scene":0
            }}"#,
            bin.len(),
            png.len()
        );
        let glb = wrap_glb(&json_str, &bin);
        let model = crate::read(&glb).expect("read glb");
        assert_eq!(model.textures.len(), 2);
        assert_eq!(model.images.len(), 1, "shared image index deduplicated");
        assert_eq!(model.textures[0].image, 0);
        assert_eq!(model.textures[1].image, 0);

        // Exact budget (8 bytes for one 2x1 RGBA image) succeeds because image is decoded ONCE.
        let baked = try_bake_model_with_texture_budget(&model, 8)
            .expect("deduplicated image fits in 8-byte budget");
        assert_eq!(baked.images.len(), 1);
        let decoded = baked.images[0].as_ref().expect("decoded image");
        assert_eq!((decoded.width, decoded.height), (2, 1));
        assert_eq!(
            decoded.pixels, straight_pixels,
            "straight-alpha RGB must not be premultiplied"
        );

        // Tighter budget (7 bytes) rejects with ReadError::TooLarge.
        assert_eq!(
            try_bake_model_with_texture_budget(&model, 7).unwrap_err(),
            ReadError::TooLarge
        );
    }

    #[test]
    fn rejects_oversized_png_header_against_default_texture_budget_without_oom() {
        let mut bin = Vec::new();
        for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
            bin.extend_from_slice(&f.to_le_bytes());
        }
        // Header-only PNG claiming 4097x4097 RGBA (~67.1 MiB > 64 MiB MAX_DECODED_TEXTURE_BYTES).
        let mut ihdr = Vec::with_capacity(13);
        ihdr.extend_from_slice(&4097u32.to_be_bytes());
        ihdr.extend_from_slice(&4097u32.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        let mut huge_png = Vec::new();
        huge_png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        huge_png.extend_from_slice(&png_chunk(b"IHDR", &ihdr));
        let png_offset = bin.len();
        bin.extend_from_slice(&huge_png);

        let json_str = format!(
            r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}},{{"buffer":0,"byteOffset":{png_offset},"byteLength":{}}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}}],"images":[{{"bufferView":1,"mimeType":"image/png"}}],"textures":[{{"source":0}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}}}}]}}],"nodes":[{{"mesh":0}}],"scenes":[{{"nodes":[0]}}],"scene":0}}"#,
            bin.len(),
            huge_png.len()
        );
        let glb = wrap_glb(&json_str, &bin);
        let model = crate::read(&glb).expect("read glb");
        assert_eq!(try_bake_model(&model).unwrap_err(), ReadError::TooLarge);
    }

    #[test]
    fn build_draw_list_places_opaque_and_mask_first_and_sorts_blend_back_to_front() {
        let mut bin = Vec::new();
        for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
            bin.extend_from_slice(&f.to_le_bytes());
        }
        // 5 nodes:
        // node 0: Blend at z = +2.0 (nearest to +Z camera)
        // node 1: Opaque at z = 0.0
        // node 2: Blend at z = -3.0 (farthest from +Z camera)
        // node 3: Mask at z = +1.0
        // node 4: Blend at z = -0.5 (middle depth)
        let json_str = format!(
            r#"{{
              "asset":{{"version":"2.0"}},
              "buffers":[{{"byteLength":{}}}],
              "bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}}],
              "accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}}],
              "materials":[
                {{"alphaMode":"OPAQUE"}},
                {{"alphaMode":"MASK","alphaCutoff":0.5}},
                {{"alphaMode":"BLEND"}}
              ],
              "meshes":[
                {{"primitives":[{{"attributes":{{"POSITION":0}},"material":0}}]}},
                {{"primitives":[{{"attributes":{{"POSITION":0}},"material":1}}]}},
                {{"primitives":[{{"attributes":{{"POSITION":0}},"material":2}}]}}
              ],
              "nodes":[
                {{"mesh":2,"translation":[0,0,2]}},
                {{"mesh":0,"translation":[0,0,0]}},
                {{"mesh":2,"translation":[0,0,-3]}},
                {{"mesh":1,"translation":[0,0,1]}},
                {{"mesh":2,"translation":[0,0,-0.5]}}
              ],
              "scenes":[{{"nodes":[0,1,2,3,4]}}],
              "scene":0
            }}"#,
            bin.len()
        );
        let glb = wrap_glb(&json_str, &bin);
        let model = crate::read(&glb).expect("read glb");
        let baked = try_bake_model(&model).expect("bake model");

        // Camera at +Z looking toward origin (yaw = 0 deg):
        // Opaque (1) & Mask (3) come first in scene order, then Blend farthest-to-nearest: 2 (-3), 4 (-0.5), 0 (+2).
        let (view_front, _, _) = orbit_camera_matrices(0.0, 0.0, 5.0, 35.0, 1.0);
        let ordered_front = build_draw_list(&baked, &view_front, None);
        let front_indices: Vec<usize> = ordered_front.iter().map(|o| o.draw_index).collect();
        assert_eq!(front_indices, vec![1, 3, 2, 4, 0]);
        assert!(ordered_front[2].view_depth > ordered_front[3].view_depth);
        assert!(ordered_front[3].view_depth > ordered_front[4].view_depth);

        // Orbit 180 deg to -Z looking toward origin: Blend order reverses to 0 (+2), 4 (-0.5), 2 (-3).
        let (view_back, _, _) = orbit_camera_matrices(180.0, 0.0, 5.0, 35.0, 1.0);
        let ordered_back = build_draw_list(&baked, &view_back, None);
        let back_indices: Vec<usize> = ordered_back.iter().map(|o| o.draw_index).collect();
        assert_eq!(back_indices, vec![1, 3, 0, 4, 2]);
    }
}
