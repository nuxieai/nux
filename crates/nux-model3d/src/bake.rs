//! Pure-Rust PBR mesh baking, unit-sphere framing, orbit camera matrices, and
//! studio lighting uniform packing for native `<model3d>` rendering.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use crate::error::ReadError;
use crate::math::{self, Matrix};
use crate::model::{AlphaMode, DEFAULT_MATERIAL, Model, MorphTarget, Primitive, TextureRef};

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
/// Whether this build includes a built-in encoded-image decoder for
/// [`decode_model_images`] and [`try_bake_model`] (Apple ImageIO on Apple
/// targets, or `nux-image-codec/software-decoders` elsewhere).
pub const HAS_BUILT_IN_IMAGE_DECODER: bool = nux_image_codec::HAS_BUILT_IN_IMAGE_DECODER;
/// Size in bytes of the packed `ModelGlobals` UBO (`model3d_pbr.wgsl`).
pub const MODEL3D_UBO_BYTE_SIZE: usize = 368;
/// Maximum number of skeletal joints supported by the GPU vertex-shader skinning
/// UBO (`NuxDeform3d.joints`, 128 affine joints x 3 rows = 6,144 bytes).
pub const MAX_GPU_SKIN_JOINTS: usize = 128;
/// Maximum number of active morph targets supported by the GPU vertex-shader
/// deformation UBO (`NuxDeform3d.active_morphs`, 64 entries = 1,024 bytes).
pub const MAX_GPU_MORPH_TARGETS: usize = crate::MAX_MORPH_TARGETS_PER_PRIMITIVE;
/// Size in bytes of the packed `NuxDeform3d` UBO (`16 + 1024 + 6144 = 7,184` bytes,
/// well below the 16 KiB WebGL2 / Vulkan minimum uniform block size limit).
pub const GPU_DEFORM_UBO_BYTE_SIZE: usize =
    16 + MAX_GPU_MORPH_TARGETS * 16 + MAX_GPU_SKIN_JOINTS * 48;
/// Interleaved per-vertex GPU skinning attribute stride (`joints: [u16; 4]` = 8 B
/// + `weights: [f32; 4]` = 16 B = 24 bytes).
pub const GPU_SKIN_VERTEX_STRIDE: usize = 24;
/// Maximum width (in texels) of a primitive's static `rgba32float` morph-delta texture.
pub const MAX_GPU_MORPH_TEX_WIDTH: u32 = 2048;
/// Maximum total texels in one primitive's static `rgba32float` morph-delta texture
/// (`2048 * 1024 = 2,097,152` texels = 32 MiB).
pub const MAX_GPU_MORPH_TEXELS: usize = 2_097_152;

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
        if let Some(dims) = nux_image_codec::peek_encoded_image_dimensions(&img.bytes) {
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
                || dims.width > nux_image_codec::MAX_IMAGE_DIMENSION
                || dims.height > nux_image_codec::MAX_IMAGE_DIMENSION
                || needed > remaining
            {
                return Err(ReadError::TooLarge);
            }
        }
        match nux_image_codec::decode_straight_rgba_with_limit(&img.bytes, remaining) {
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
    /// `true` when this mesh's rest-baked `vertices` already had at least one
    /// non-zero rest morph target weight applied.
    pub rest_has_nonzero_morph: bool,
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
    /// Resting bounding-box minimum in unit-sphere normalized coordinates
    /// (`(model.bounds.min - center) * norm_scale`).
    pub norm_min: [f32; 3],
    /// Resting bounding-box maximum in unit-sphere normalized coordinates
    /// (`(model.bounds.max - center) * norm_scale`).
    pub norm_max: [f32; 3],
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
/// of the upper-left 3x3 of `m`, rescaling the basis columns first so tiny or
/// large uniform scales (e.g. millimeter-authored glTF models) match the GPU
/// `transform_normal` WGSL helper without underflowing `1e-6`.
fn transform_normal_cofactor(m: &Matrix, n: [f32; 3]) -> [f32; 3] {
    let raw_c0 = [m[0], m[1], m[2]];
    let raw_c1 = [m[4], m[5], m[6]];
    let raw_c2 = [m[8], m[9], m[10]];
    let len3 = |v: [f32; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let basis_scale = len3(raw_c0).max(len3(raw_c1)).max(len3(raw_c2));
    let inv_scale = if basis_scale > 1e-20 && basis_scale.is_finite() {
        basis_scale.recip()
    } else {
        1.0
    };
    let c0 = [
        raw_c0[0] * inv_scale,
        raw_c0[1] * inv_scale,
        raw_c0[2] * inv_scale,
    ];
    let c1 = [
        raw_c1[0] * inv_scale,
        raw_c1[1] * inv_scale,
        raw_c1[2] * inv_scale,
    ];
    let c2 = [
        raw_c2[0] * inv_scale,
        raw_c2[1] * inv_scale,
        raw_c2[2] * inv_scale,
    ];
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

/// Blends active non-zero morph target deltas into one vertex's local position,
/// normal, and optional tangent (re-normalizing normal and tangent xyz while
/// preserving tangent handedness `w`), prior to skeletal skinning.
pub fn apply_morph_target_deltas(
    vertex: usize,
    active_morphs: &[(&MorphTarget, f32)],
    mut position: [f32; 3],
    mut normal: Option<[f32; 3]>,
    mut tangent: Option<[f32; 4]>,
) -> ([f32; 3], Option<[f32; 3]>, Option<[f32; 4]>) {
    let base_normal = normal;
    let base_tangent = tangent;
    let mut normal_modified = false;
    let mut tangent_modified = false;
    for &(target, weight) in active_morphs {
        if let Some(dp) = target.positions.as_deref().and_then(|d| d.get(vertex)) {
            position[0] += weight * dp[0];
            position[1] += weight * dp[1];
            position[2] += weight * dp[2];
        }
        if let Some(ref mut n) = normal
            && let Some(dn) = target.normals.as_deref().and_then(|d| d.get(vertex))
        {
            n[0] += weight * dn[0];
            n[1] += weight * dn[1];
            n[2] += weight * dn[2];
            normal_modified = true;
        }
        if let Some(ref mut t) = tangent
            && let Some(dt) = target.tangents.as_deref().and_then(|d| d.get(vertex))
        {
            t[0] += weight * dt[0];
            t[1] += weight * dt[1];
            t[2] += weight * dt[2];
            tangent_modified = true;
        }
    }
    if normal_modified && let Some(n) = normal {
        normal = Some(normalize3(n).or(base_normal).unwrap_or([0.0, 1.0, 0.0]));
    }
    if tangent_modified && let Some(t) = tangent {
        let fallback_xyz = base_tangent.map_or([1.0, 0.0, 0.0], |bt| [bt[0], bt[1], bt[2]]);
        let xyz = normalize3([t[0], t[1], t[2]]).unwrap_or(fallback_xyz);
        tangent = Some([xyz[0], xyz[1], xyz[2], t[3]]);
    }
    (position, normal, tangent)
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
    bake_primitive_deformed(prim, None, skinning, remaining_vertices, remaining_indices)
}

/// Bakes one primitive with optional glTF 2.0 morph target weights (applied
/// prior to skinning) and optional skeletal `skinning` matrices into
/// interleaved 56-byte `PbrVertex` + `u32` index streams.
///
/// Note: `model3d_pbr.wgsl` derives its normal-map tangent basis from
/// screen-space derivatives of the morphed/skinned world positions and UVs
/// rather than a vertex tangent stream, while `MorphTarget::tangents` remains
/// parsed and blendable via [`apply_morph_target_deltas`].
pub fn bake_primitive_deformed(
    prim: &Primitive,
    morph_weights: Option<&[f32]>,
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

    let active_morphs: Vec<(&MorphTarget, f32)> = match morph_weights {
        Some(weights) if !prim.morph_targets.is_empty() => prim
            .morph_targets
            .iter()
            .zip(weights.iter().copied())
            .filter(|(_, w)| w.is_finite() && *w != 0.0)
            .collect(),
        _ => Vec::new(),
    };

    let (vertices, indices) = if let Some(normals) = prim.normals.as_deref() {
        let mut verts = Vec::with_capacity(positions.len());
        for (i, &base_pos) in positions.iter().enumerate() {
            let base_normal = normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]);
            let (pos, normal) = if active_morphs.is_empty() {
                (base_pos, base_normal)
            } else {
                let (mp, mn, _) =
                    apply_morph_target_deltas(i, &active_morphs, base_pos, Some(base_normal), None);
                (mp, mn.unwrap_or(base_normal))
            };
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
        // Synthesize flat triangle normals for un-normalled meshes (after optional morphing + skinning).
        let tri_count = prim.indices.len() / 3;
        let mut verts = Vec::with_capacity(tri_count * 3);
        let mut idxs = Vec::with_capacity(tri_count * 3);
        let pos_of = |vi: usize| -> Option<[f32; 3]> {
            let base_p = *positions.get(vi)?;
            let p = if active_morphs.is_empty() {
                base_p
            } else {
                apply_morph_target_deltas(vi, &active_morphs, base_p, None, None).0
            };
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

    // Compute `local_center` as the unique referenced-vertex mean so rest pose,
    // CPU fallback, and GPU vertex-shader deformation use one consistent
    // transparent sorting convention even on asymmetrically tessellated meshes.
    let mut sum = [0.0f64; 3];
    let mut count: u64 = 0;
    if indices.is_empty() {
        for v in &vertices {
            if v.position.iter().all(|c| c.is_finite()) {
                sum[0] += f64::from(v.position[0]);
                sum[1] += f64::from(v.position[1]);
                sum[2] += f64::from(v.position[2]);
                count = count.saturating_add(1);
            }
        }
    } else {
        let mut seen = vec![false; vertices.len()];
        for &idx in &indices {
            let vi = idx as usize;
            if let Some(flag) = seen.get_mut(vi)
                && !*flag
            {
                *flag = true;
                if let Some(v) = vertices.get(vi)
                    && v.position.iter().all(|c| c.is_finite())
                {
                    sum[0] += f64::from(v.position[0]);
                    sum[1] += f64::from(v.position[1]);
                    sum[2] += f64::from(v.position[2]);
                    count = count.saturating_add(1);
                }
            }
        }
    }
    let local_center = if count > 0 {
        let inv = (count as f64).recip();
        [
            (sum[0] * inv) as f32,
            (sum[1] * inv) as f32,
            (sum[2] * inv) as f32,
        ]
    } else {
        [0.0, 0.0, 0.0]
    };
    Ok((vertices, indices, local_center))
}

/// Texel base offsets inside a primitive's target-major `rgba32float` morph-delta
/// texture for one glTF morph target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuMorphTargetLayout {
    pub pos_base: Option<u32>,
    pub norm_base: Option<u32>,
}

/// Static immutable per-primitive GPU deformation buffers (prepared once per
/// unique deformed primitive and uploaded once to GPU memory).
///
/// Underlying byte slices are reference-counted (`Arc<[u8]>`) so multiple
/// `BakedMesh` variants of the same `(mesh, primitive)` (e.g., nodes with
/// different rest morph weights) share immutable morph-delta textures,
/// undeformed bind-pose vertex streams, and skin streams without duplicating RAM.
#[derive(Clone, Debug)]
pub struct GpuPrimitiveDeformData {
    pub vertex_count: u32,
    /// Undeformed bind-pose `PbrVertex` stream (`56 B/vert`) when the primitive's
    /// rest-baked `BakedMesh` differs from bind pose (`skin.is_some()` or non-zero
    /// rest morph weights). `None` means the static `BakedMesh` vertex buffer is
    /// already the exact undeformed bind pose (zero duplicate vertex memory).
    pub undeformed_vertex_bytes: Option<Arc<[u8]>>,
    /// Pre-validated, pre-normalized per-vertex `JOINTS_0` (`[u16; 4]`) +
    /// `WEIGHTS_0` (`[f32; 4]`) stream (`24 B/vert`). `None` for morph-only primitives.
    pub skin_vertex_bytes: Option<Arc<[u8]>>,
    /// Power-of-two width in `{16, 32, ..., 2048}` of `morph_tex_rgba32f_bytes`,
    /// or `0` when this primitive has no morph delta texels.
    pub morph_tex_width: u32,
    pub morph_tex_height: u32,
    /// Tightly-packed `morph_tex_width * morph_tex_height * 16` little-endian
    /// `rgba32float` bytes in target-major order (`pos` plane then `norm` plane).
    pub morph_tex_rgba32f_bytes: Arc<[u8]>,
    /// Per-target texel base offsets indexed 1:1 with `prim.morph_targets`.
    pub morph_targets: Vec<GpuMorphTargetLayout>,
    /// Lazily prepared per-joint conservative AABBs and exact linear centroid
    /// accumulators (shared via `Arc` across rest-weight variants and accounted
    /// inside `ModelGpuDeformCache`'s CPU byte caps so static models pay zero
    /// registration memory or work).
    pub joint_bounds: Option<Arc<PrimJointBounds>>,
}

/// Exact zero-allocation GPU/CPU byte estimate for a GPU-deform-eligible
/// primitive, separated by immutable sub-buffer so callers can account for
/// shared morph/undeformed/skin buffers accurately before allocating.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuDeformByteEstimate {
    pub vertex_count: u32,
    pub undeformed_vb_bytes: u64,
    pub skin_vb_bytes: u64,
    pub morph_tex_bytes: u64,
}

impl GpuDeformByteEstimate {
    /// Total static GPU bytes required for this primitive if none of its
    /// sub-buffers are shared with another uploaded primitive.
    pub fn total_bytes(&self) -> u64 {
        self.undeformed_vb_bytes
            .saturating_add(self.skin_vb_bytes)
            .saturating_add(self.morph_tex_bytes)
    }
}

/// Precomputed per-joint local-space AABBs and exact linear centroid accumulators
/// for a skinned primitive, enabling conservative O(active_joints + active_morphs)
/// shadow-frustum bounds AND exact weight-averaged sorting centers (including
/// per-joint localized morph contributions) without scanning vertices every frame.
#[derive(Clone, Debug, Default)]
pub struct PrimJointBounds {
    /// `(joint_index, local_min, local_max)` for each joint influencing >= 1
    /// referenced vertex.
    pub joints: Vec<(u16, [f32; 3], [f32; 3])>,
    /// Optional local AABB of referenced vertices whose skinning falls back to `IDENTITY`.
    pub unskinned: Option<([f32; 3], [f32; 3])>,
    /// Per-joint `(joint_index, weighted_pos_sum, weight_sum)` over referenced
    /// finite vertices matching `blended_skin_matrix` weight normalization so the
    /// exact vertex-averaged skinned centroid `sum_j (M_j * [weighted_pos_sum_j; weight_sum_j]) / vertex_count`
    /// is evaluated in O(active_joints) for transparent draw sorting.
    pub centroid_joints: Vec<(u16, [f32; 3], f32)>,
    /// Per-morph-target sparse per-joint weighted delta sums `(joint_index, delta_sum)`
    /// over referenced finite vertices so combined skinning + localized morphs
    /// transform each joint's morph displacement through that joint's 3x3 matrix.
    pub centroid_morph_joints: Vec<Vec<(u16, [f32; 3])>>,
    /// Per-morph-target delta sum over referenced finite vertices whose skinning
    /// falls back to `IDENTITY`.
    pub centroid_morph_unskinned: Vec<[f32; 3]>,
    /// Sum of local positions of referenced finite vertices whose skinning falls back to `IDENTITY`.
    pub centroid_unskinned_pos_sum: [f32; 3],
    /// Count of referenced finite vertices whose skinning falls back to `IDENTITY`.
    pub centroid_unskinned_count: u32,
    /// Total referenced finite vertex count contributing to `centroid_joints` + `centroid_unskinned_pos_sum`.
    pub centroid_vertex_count: u32,
}

impl PrimJointBounds {
    /// Approximate retained heap byte footprint of this per-joint bound &
    /// centroid table (accounted under GPU deformation CPU byte budgets).
    pub fn heap_bytes(&self) -> usize {
        let mut total = self
            .joints
            .len()
            .saturating_mul(std::mem::size_of::<(u16, [f32; 3], [f32; 3])>());
        total = total.saturating_add(
            self.centroid_joints
                .len()
                .saturating_mul(std::mem::size_of::<(u16, [f32; 3], f32)>()),
        );
        total = total.saturating_add(
            self.centroid_morph_joints
                .len()
                .saturating_mul(std::mem::size_of::<Vec<(u16, [f32; 3])>>()),
        );
        for v in &self.centroid_morph_joints {
            total = total.saturating_add(
                v.len()
                    .saturating_mul(std::mem::size_of::<(u16, [f32; 3])>()),
            );
        }
        total = total.saturating_add(
            self.centroid_morph_unskinned
                .len()
                .saturating_mul(std::mem::size_of::<[f32; 3]>()),
        );
        total
    }
}

/// Zero-allocation O(morph_targets) conservative upper bound on
/// `compute_prim_joint_bounds(prim, joint_count).heap_bytes()`, matching every
/// vector allocation accounted by [`PrimJointBounds::heap_bytes`] so budget
/// preflight never under-estimates CPU deformation metadata.
pub fn estimate_prim_joint_bounds_max_heap_bytes(prim: &Primitive, joint_count: usize) -> usize {
    if prim.positions.is_empty() || joint_count == 0 {
        return 0;
    }
    let active_joint_cap = if prim.influences.is_empty() {
        0
    } else {
        joint_count.min(usize::from(u16::MAX) + 1)
    };
    let morph_count = prim.morph_targets.len().min(MAX_GPU_MORPH_TARGETS);
    let pos_morph_count = prim
        .morph_targets
        .iter()
        .take(morph_count)
        .filter(|mt| mt.positions.is_some())
        .count();
    let mut total =
        active_joint_cap.saturating_mul(std::mem::size_of::<(u16, [f32; 3], [f32; 3])>());
    total = total.saturating_add(
        active_joint_cap.saturating_mul(std::mem::size_of::<(u16, [f32; 3], f32)>()),
    );
    total = total.saturating_add(
        morph_count.saturating_mul(std::mem::size_of::<Vec<(u16, [f32; 3])>>()),
    );
    total = total.saturating_add(
        pos_morph_count
            .saturating_mul(active_joint_cap)
            .saturating_mul(std::mem::size_of::<(u16, [f32; 3])>()),
    );
    total = total.saturating_add(morph_count.saturating_mul(std::mem::size_of::<[f32; 3]>()));
    total
}

/// Returns a per-vertex mask marking vertices referenced by `prim.indices`
/// (or all vertices when `prim.indices` is empty) so bounds and sorting centers
/// ignore unreferenced vertices in shared glTF position accessors.
pub fn referenced_vertex_mask(prim: &Primitive) -> Vec<bool> {
    let vcount = prim.positions.len();
    if prim.indices.is_empty() {
        return vec![true; vcount];
    }
    let mut mask = vec![false; vcount];
    for &idx in prim.indices.iter() {
        if let Some(slot) = mask.get_mut(idx as usize) {
            *slot = true;
        }
    }
    mask
}

/// Builds per-joint local-space AABBs and exact linear centroid weights
/// (including per-joint morph contributions) over `prim`'s referenced vertices
/// once at asset registration time.
pub fn compute_prim_joint_bounds(prim: &Primitive, joint_count: usize) -> PrimJointBounds {
    let vcount = prim.positions.len();
    if vcount == 0 || joint_count == 0 {
        return PrimJointBounds::default();
    }
    let ref_mask = referenced_vertex_mask(prim);
    let morph_count = prim.morph_targets.len().min(MAX_GPU_MORPH_TARGETS);
    let mut mins: Vec<[f32; 3]> = vec![[f32::INFINITY; 3]; joint_count];
    let mut maxs: Vec<[f32; 3]> = vec![[f32::NEG_INFINITY; 3]; joint_count];
    let mut touched: Vec<bool> = vec![false; joint_count];
    let mut weighted_pos_sums: Vec<[f64; 3]> = vec![[0.0; 3]; joint_count];
    let mut weight_sums: Vec<f64> = vec![0.0; joint_count];
    let mut morph_joint_sums: Vec<Vec<[f64; 3]>> = if morph_count > 0 {
        vec![vec![[0.0; 3]; joint_count]; morph_count]
    } else {
        Vec::new()
    };
    let mut morph_unskinned_sums: Vec<[f64; 3]> = vec![[0.0; 3]; morph_count];
    let mut unskinned_min = [f32::INFINITY; 3];
    let mut unskinned_max = [f32::NEG_INFINITY; 3];
    let mut any_unskinned = false;
    let mut unskinned_pos_sum = [0.0f64; 3];
    let mut unskinned_count: u32 = 0;
    let mut vertex_count: u32 = 0;

    for (vi, &p) in prim.positions.iter().enumerate() {
        if !ref_mask.get(vi).copied().unwrap_or(false) || !p.iter().all(|c| c.is_finite()) {
            continue;
        }
        vertex_count = vertex_count.saturating_add(1);
        let mut total_abs = 0.0f32;
        let mut has_nonfinite_weight = false;
        for inf in &prim.influences {
            let Some(&joints) = inf.joints.get(vi) else {
                continue;
            };
            let Some(&weights) = inf.weights.get(vi) else {
                continue;
            };
            for (j, w) in joints.into_iter().zip(weights) {
                let ji = usize::from(j);
                if w == 0.0 || ji >= joint_count {
                    continue;
                }
                if !w.is_finite() {
                    has_nonfinite_weight = true;
                    break;
                }
                total_abs += w.abs();
            }
        }
        if !has_nonfinite_weight && total_abs > 0.0 && total_abs.is_finite() {
            let inv = f64::from(total_abs.recip());
            for inf in &prim.influences {
                let Some(&joints) = inf.joints.get(vi) else {
                    continue;
                };
                let Some(&weights) = inf.weights.get(vi) else {
                    continue;
                };
                for (j, w) in joints.into_iter().zip(weights) {
                    let ji = usize::from(j);
                    if w == 0.0 || ji >= joint_count {
                        continue;
                    }
                    let nw = f64::from(w) * inv;
                    if let (Some(jmin), Some(jmax), Some(jt), Some(wpos), Some(wsum)) = (
                        mins.get_mut(ji),
                        maxs.get_mut(ji),
                        touched.get_mut(ji),
                        weighted_pos_sums.get_mut(ji),
                        weight_sums.get_mut(ji),
                    ) {
                        jmin[0] = jmin[0].min(p[0]);
                        jmin[1] = jmin[1].min(p[1]);
                        jmin[2] = jmin[2].min(p[2]);
                        jmax[0] = jmax[0].max(p[0]);
                        jmax[1] = jmax[1].max(p[1]);
                        jmax[2] = jmax[2].max(p[2]);
                        *jt = true;
                        wpos[0] += nw * f64::from(p[0]);
                        wpos[1] += nw * f64::from(p[1]);
                        wpos[2] += nw * f64::from(p[2]);
                        *wsum += nw;
                    }
                    for ti in 0..morph_count {
                        if let Some(d) = prim
                            .morph_targets
                            .get(ti)
                            .and_then(|mt| mt.positions.as_deref())
                            .and_then(|ps| ps.get(vi))
                            .copied()
                            .filter(|d| {
                                d.iter().all(|c| c.is_finite())
                                    && (d[0] != 0.0 || d[1] != 0.0 || d[2] != 0.0)
                            })
                            && let Some(mj) = morph_joint_sums.get_mut(ti).and_then(|v| v.get_mut(ji))
                        {
                            mj[0] += nw * f64::from(d[0]);
                            mj[1] += nw * f64::from(d[1]);
                            mj[2] += nw * f64::from(d[2]);
                        }
                    }
                }
            }
        } else if let Some(first_j) = prim
            .influences
            .first()
            .and_then(|inf| inf.joints.get(vi))
            .map(|j| usize::from(j[0]))
            .filter(|&ji| ji < joint_count)
        {
            if let (Some(jmin), Some(jmax), Some(jt), Some(wpos), Some(wsum)) = (
                mins.get_mut(first_j),
                maxs.get_mut(first_j),
                touched.get_mut(first_j),
                weighted_pos_sums.get_mut(first_j),
                weight_sums.get_mut(first_j),
            ) {
                jmin[0] = jmin[0].min(p[0]);
                jmin[1] = jmin[1].min(p[1]);
                jmin[2] = jmin[2].min(p[2]);
                jmax[0] = jmax[0].max(p[0]);
                jmax[1] = jmax[1].max(p[1]);
                jmax[2] = jmax[2].max(p[2]);
                *jt = true;
                wpos[0] += f64::from(p[0]);
                wpos[1] += f64::from(p[1]);
                wpos[2] += f64::from(p[2]);
                *wsum += 1.0;
            }
            for ti in 0..morph_count {
                if let Some(d) = prim
                    .morph_targets
                    .get(ti)
                    .and_then(|mt| mt.positions.as_deref())
                    .and_then(|ps| ps.get(vi))
                    .copied()
                    .filter(|d| {
                        d.iter().all(|c| c.is_finite())
                            && (d[0] != 0.0 || d[1] != 0.0 || d[2] != 0.0)
                    })
                    && let Some(mj) = morph_joint_sums
                        .get_mut(ti)
                        .and_then(|v| v.get_mut(first_j))
                {
                    mj[0] += f64::from(d[0]);
                    mj[1] += f64::from(d[1]);
                    mj[2] += f64::from(d[2]);
                }
            }
        } else {
            unskinned_min[0] = unskinned_min[0].min(p[0]);
            unskinned_min[1] = unskinned_min[1].min(p[1]);
            unskinned_min[2] = unskinned_min[2].min(p[2]);
            unskinned_max[0] = unskinned_max[0].max(p[0]);
            unskinned_max[1] = unskinned_max[1].max(p[1]);
            unskinned_max[2] = unskinned_max[2].max(p[2]);
            any_unskinned = true;
            unskinned_pos_sum[0] += f64::from(p[0]);
            unskinned_pos_sum[1] += f64::from(p[1]);
            unskinned_pos_sum[2] += f64::from(p[2]);
            unskinned_count = unskinned_count.saturating_add(1);
            for ti in 0..morph_count {
                if let Some(d) = prim
                    .morph_targets
                    .get(ti)
                    .and_then(|mt| mt.positions.as_deref())
                    .and_then(|ps| ps.get(vi))
                    .copied()
                    .filter(|d| {
                        d.iter().all(|c| c.is_finite())
                            && (d[0] != 0.0 || d[1] != 0.0 || d[2] != 0.0)
                    })
                    && let Some(mu) = morph_unskinned_sums.get_mut(ti)
                {
                    mu[0] += f64::from(d[0]);
                    mu[1] += f64::from(d[1]);
                    mu[2] += f64::from(d[2]);
                }
            }
        }
    }

    let mut joints = Vec::new();
    let mut centroid_joints = Vec::new();
    for ji in 0..joint_count {
        if touched.get(ji).copied().unwrap_or(false)
            && let Ok(ju16) = u16::try_from(ji)
            && let (Some(&jmin), Some(&jmax), Some(&wpos), Some(&wsum)) = (
                mins.get(ji),
                maxs.get(ji),
                weighted_pos_sums.get(ji),
                weight_sums.get(ji),
            )
        {
            joints.push((ju16, jmin, jmax));
            centroid_joints.push((
                ju16,
                [wpos[0] as f32, wpos[1] as f32, wpos[2] as f32],
                wsum as f32,
            ));
        }
    }
    let centroid_morph_joints: Vec<Vec<(u16, [f32; 3])>> = morph_joint_sums
        .into_iter()
        .map(|per_joint| {
            let mut sparse = Vec::new();
            for (ji, s) in per_joint.into_iter().enumerate() {
                if (s[0].abs() > 1e-12 || s[1].abs() > 1e-12 || s[2].abs() > 1e-12)
                    && let Ok(ju16) = u16::try_from(ji)
                {
                    sparse.push((ju16, [s[0] as f32, s[1] as f32, s[2] as f32]));
                }
            }
            sparse
        })
        .collect();
    let centroid_morph_unskinned: Vec<[f32; 3]> = morph_unskinned_sums
        .into_iter()
        .map(|s| [s[0] as f32, s[1] as f32, s[2] as f32])
        .collect();
    PrimJointBounds {
        joints,
        unskinned: any_unskinned.then_some((unskinned_min, unskinned_max)),
        centroid_joints,
        centroid_morph_joints,
        centroid_morph_unskinned,
        centroid_unskinned_pos_sum: [
            unskinned_pos_sum[0] as f32,
            unskinned_pos_sum[1] as f32,
            unskinned_pos_sum[2] as f32,
        ],
        centroid_unskinned_count: unskinned_count,
        centroid_vertex_count: vertex_count,
    }
}

/// Zero-allocation eligibility check and exact byte-size estimator matching
/// [`build_gpu_primitive_deform_data`] rule-for-rule (including
/// [`MAX_GPU_SKIN_JOINTS`], [`MAX_GPU_MORPH_TARGETS`], and
/// [`MAX_GPU_MORPH_TEXELS`]).
pub fn estimate_gpu_primitive_deform_bytes(
    model: &Model,
    bm: &BakedMesh,
) -> Option<GpuDeformByteEstimate> {
    let prim = model
        .meshes
        .get(bm.mesh)
        .and_then(|m| m.primitives.get(bm.primitive))?;
    prim.normals.as_deref()?;
    let vcount = prim.positions.len();
    if vcount == 0 || vcount > MAX_BAKED_VERTICES || bm.vertices.len() != vcount {
        return None;
    }
    let vertex_count = u32::try_from(vcount).ok()?;
    let has_skin = bm.skin.is_some();
    let has_morphs = !prim.morph_targets.is_empty();
    if !has_skin && !has_morphs {
        return None;
    }

    let skin_vb_bytes = if let Some(skin_idx) = bm.skin {
        let skin = model.skins.get(skin_idx)?;
        let joint_count = skin.joints.len().min(skin.inverse_bind_matrices.len());
        if joint_count > MAX_GPU_SKIN_JOINTS || prim.influences.len() > 1 {
            return None;
        }
        if let Some(inf) = prim.influences.first() {
            if inf.joints.len() < vcount || inf.weights.len() < vcount {
                return None;
            }
            u64::from(vertex_count).checked_mul(GPU_SKIN_VERTEX_STRIDE as u64)?
        } else {
            0
        }
    } else {
        0
    };

    if prim.morph_targets.len() > MAX_GPU_MORPH_TARGETS {
        return None;
    }
    let mut total_texels: usize = 0;
    for mt in &prim.morph_targets {
        if mt.positions.is_some() {
            let _ = u32::try_from(total_texels).ok()?;
            total_texels = total_texels.checked_add(vcount)?;
        }
        if mt.normals.is_some() {
            let _ = u32::try_from(total_texels).ok()?;
            total_texels = total_texels.checked_add(vcount)?;
        }
    }
    if total_texels > MAX_GPU_MORPH_TEXELS {
        return None;
    }
    let morph_tex_bytes = if total_texels > 0 {
        let total_u32 = u32::try_from(total_texels).ok()?;
        let tex_width = total_u32
            .clamp(16, MAX_GPU_MORPH_TEX_WIDTH)
            .next_power_of_two()
            .min(MAX_GPU_MORPH_TEX_WIDTH);
        let tex_height = total_u32.div_ceil(tex_width);
        let texel_cap = u64::from(tex_width).checked_mul(u64::from(tex_height))?;
        texel_cap.checked_mul(16)?
    } else {
        0
    };

    let undeformed_vb_bytes = if bm.skin.is_some() || bm.rest_has_nonzero_morph {
        u64::from(vertex_count).checked_mul(PbrVertex::STRIDE_BYTES as u64)?
    } else {
        0
    };

    Some(GpuDeformByteEstimate {
        vertex_count,
        undeformed_vb_bytes,
        skin_vb_bytes,
        morph_tex_bytes,
    })
}

/// Packs pre-validated, pre-normalized per-vertex `JOINTS_0`/`WEIGHTS_0`
/// stream (`24 B/vert`) for `prim` and `joint_count`.
pub fn build_gpu_skin_vertex_bytes(
    prim: &Primitive,
    vcount: usize,
    joint_count: usize,
) -> Option<Arc<[u8]>> {
    if joint_count > MAX_GPU_SKIN_JOINTS || prim.influences.len() > 1 {
        return None;
    }
    let inf = prim.influences.first()?;
    if inf.joints.len() < vcount || inf.weights.len() < vcount {
        return None;
    }
    let mut skin_bytes = Vec::with_capacity(vcount.checked_mul(GPU_SKIN_VERTEX_STRIDE)?);
    for vi in 0..vcount {
        let raw_j = *inf.joints.get(vi)?;
        let raw_w = *inf.weights.get(vi)?;
        let mut valid_j = [0u16; 4];
        let mut valid_w = [0.0f32; 4];
        let mut total = 0.0f32;
        for k in 0..4 {
            let j = raw_j[k];
            let w = raw_w[k];
            if w == 0.0 || usize::from(j) >= joint_count {
                continue;
            }
            valid_j[k] = j;
            valid_w[k] = w;
            total += w.abs();
        }
        if total > 0.0 && total.is_finite() {
            let inv = total.recip();
            for w in &mut valid_w {
                *w *= inv;
            }
        } else if usize::from(raw_j[0]) < joint_count {
            valid_j = [raw_j[0], 0, 0, 0];
            valid_w = [1.0, 0.0, 0.0, 0.0];
        } else {
            valid_j = [0, 0, 0, 0];
            valid_w = [0.0, 0.0, 0.0, 0.0];
        }
        for j in valid_j {
            skin_bytes.extend_from_slice(&j.to_le_bytes());
        }
        for w in valid_w {
            skin_bytes.extend_from_slice(&w.to_le_bytes());
        }
    }
    Some(Arc::from(skin_bytes))
}

/// Packs target-major `rgba32float` morph-delta texture bytes and per-target
/// texel offsets for `prim`.
pub fn build_gpu_morph_texture(
    prim: &Primitive,
    vcount: usize,
) -> Option<(u32, u32, Arc<[u8]>, Vec<GpuMorphTargetLayout>)> {
    if prim.morph_targets.len() > MAX_GPU_MORPH_TARGETS {
        return None;
    }
    let mut total_texels: usize = 0;
    let mut morph_targets = Vec::with_capacity(prim.morph_targets.len());
    for mt in &prim.morph_targets {
        let pos_base = if mt.positions.is_some() {
            let base = u32::try_from(total_texels).ok()?;
            total_texels = total_texels.checked_add(vcount)?;
            Some(base)
        } else {
            None
        };
        let norm_base = if mt.normals.is_some() {
            let base = u32::try_from(total_texels).ok()?;
            total_texels = total_texels.checked_add(vcount)?;
            Some(base)
        } else {
            None
        };
        morph_targets.push(GpuMorphTargetLayout {
            pos_base,
            norm_base,
        });
    }
    if total_texels > MAX_GPU_MORPH_TEXELS {
        return None;
    }
    if total_texels == 0 {
        return Some((0, 0, Arc::from([]), morph_targets));
    }
    let total_u32 = u32::try_from(total_texels).ok()?;
    let tex_width = total_u32
        .clamp(16, MAX_GPU_MORPH_TEX_WIDTH)
        .next_power_of_two()
        .min(MAX_GPU_MORPH_TEX_WIDTH);
    let tex_height = total_u32.div_ceil(tex_width);
    let texel_cap = (tex_width as usize).checked_mul(tex_height as usize)?;
    let byte_cap = texel_cap.checked_mul(16)?;
    let mut bytes = vec![0u8; byte_cap];
    let mut write_texel = 0usize;
    for mt in &prim.morph_targets {
        if let Some(pos) = mt.positions.as_deref() {
            for vi in 0..vcount {
                let dp = pos.get(vi).copied().unwrap_or([0.0; 3]);
                let off = write_texel.checked_mul(16)?;
                if let Some(dst) = bytes.get_mut(off..off.checked_add(12)?) {
                    dst[0..4].copy_from_slice(&dp[0].to_le_bytes());
                    dst[4..8].copy_from_slice(&dp[1].to_le_bytes());
                    dst[8..12].copy_from_slice(&dp[2].to_le_bytes());
                }
                write_texel = write_texel.checked_add(1)?;
            }
        }
        if let Some(norm) = mt.normals.as_deref() {
            for vi in 0..vcount {
                let dn = norm.get(vi).copied().unwrap_or([0.0; 3]);
                let off = write_texel.checked_mul(16)?;
                if let Some(dst) = bytes.get_mut(off..off.checked_add(12)?) {
                    dst[0..4].copy_from_slice(&dn[0].to_le_bytes());
                    dst[4..8].copy_from_slice(&dn[1].to_le_bytes());
                    dst[8..12].copy_from_slice(&dn[2].to_le_bytes());
                }
                write_texel = write_texel.checked_add(1)?;
            }
        }
    }
    Some((tex_width, tex_height, Arc::from(bytes), morph_targets))
}

/// Packs the undeformed bind-pose `PbrVertex` stream (`56 B/vert`) for `prim`.
pub fn build_gpu_undeformed_vertex_bytes(prim: &Primitive, vcount: usize) -> Option<Arc<[u8]>> {
    let (verts, _, _) =
        bake_primitive_deformed(prim, None, None, vcount, MAX_BAKED_INDICES).ok()?;
    let mut vb = Vec::with_capacity(verts.len().checked_mul(PbrVertex::STRIDE_BYTES)?);
    for v in &verts {
        vb.extend_from_slice(&v.to_le_bytes());
    }
    Some(Arc::from(vb))
}

/// Builds immutable GPU vertex-shader deformation resources for `bm` if it is
/// eligible for GPU skinning and/or morph-target blending.
///
/// Returns `None` when the primitive is static (neither skinned nor morphed) or
/// exceeds GPU vertex-shader limits (un-normalled flat-shaded mesh, `> 4` bone
/// influences per vertex, `> MAX_GPU_SKIN_JOINTS` joints, `> MAX_GPU_MORPH_TARGETS`
/// morph targets, or `> MAX_GPU_MORPH_TEXELS` morph delta texels), in which case
/// `<scene3d>` seamlessly falls back to CPU `bake_primitive_deformed`.
pub fn build_gpu_primitive_deform_data(
    model: &Model,
    bm: &BakedMesh,
) -> Option<GpuPrimitiveDeformData> {
    let est = estimate_gpu_primitive_deform_bytes(model, bm)?;
    let prim = model
        .meshes
        .get(bm.mesh)
        .and_then(|m| m.primitives.get(bm.primitive))?;
    let vcount = est.vertex_count as usize;

    let skin_vertex_bytes = if est.skin_vb_bytes > 0 {
        let skin = model.skins.get(bm.skin?)?;
        let joint_count = skin.joints.len().min(skin.inverse_bind_matrices.len());
        Some(build_gpu_skin_vertex_bytes(prim, vcount, joint_count)?)
    } else {
        None
    };

    let (morph_tex_width, morph_tex_height, morph_tex_rgba32f_bytes, morph_targets) =
        build_gpu_morph_texture(prim, vcount)?;

    let undeformed_vertex_bytes = if est.undeformed_vb_bytes > 0 {
        Some(build_gpu_undeformed_vertex_bytes(prim, vcount)?)
    } else {
        None
    };

    let joint_bounds = if let Some(skin_idx) = bm.skin
        && let Some(skin) = model.skins.get(skin_idx)
    {
        let joint_count = skin.joints.len().min(skin.inverse_bind_matrices.len());
        Some(Arc::new(compute_prim_joint_bounds(prim, joint_count)))
    } else {
        None
    };

    Some(GpuPrimitiveDeformData {
        vertex_count: est.vertex_count,
        undeformed_vertex_bytes,
        skin_vertex_bytes,
        morph_tex_width,
        morph_tex_height,
        morph_tex_rgba32f_bytes,
        morph_targets,
        joint_bounds,
    })
}

/// Packs one frame's active morph weights and skeletal joint matrices into the
/// 7,184-byte `NuxDeform3d` UBO consumed by `vs_main_deformed`.
///
/// Returns `None` if any joint matrix is non-finite, exceeds
/// [`MAX_GPU_SKIN_JOINTS`], or has a non-affine bottom row (`[0, 0, 0, 1]`),
/// signaling the caller to fall back cleanly to CPU `bake_primitive_deformed`.
pub fn pack_gpu_deform_ubo(
    deform: &GpuPrimitiveDeformData,
    morph_weights: &[f32],
    skin_mats: Option<&[Matrix]>,
) -> Option<[u8; GPU_DEFORM_UBO_BYTE_SIZE]> {
    let skin_enabled = deform.skin_vertex_bytes.is_some() && skin_mats.is_some();
    if let Some(mats) = skin_mats.filter(|_| skin_enabled)
        && (mats.len() > MAX_GPU_SKIN_JOINTS
            || !mats.iter().all(|m| {
                m.iter().all(|v| v.is_finite())
                    && m[3].abs() <= 1e-5
                    && m[7].abs() <= 1e-5
                    && m[11].abs() <= 1e-5
                    && (m[15] - 1.0).abs() <= 1e-5
            }))
    {
        return None;
    }

    let mut out = [0u8; GPU_DEFORM_UBO_BYTE_SIZE];
    let mut active_morph_count: u32 = 0;
    for (layout, &w) in deform.morph_targets.iter().zip(morph_weights.iter()) {
        if !w.is_finite() || w == 0.0 {
            continue;
        }
        if layout.pos_base.is_none() && layout.norm_base.is_none() {
            continue;
        }
        let idx = active_morph_count as usize;
        if idx >= MAX_GPU_MORPH_TARGETS {
            break;
        }
        let off = 16 + idx * 16;
        let pos_f = layout.pos_base.map_or(-1.0f32, |b| b as f32);
        let norm_f = layout.norm_base.map_or(-1.0f32, |b| b as f32);
        out[off..off + 4].copy_from_slice(&w.to_le_bytes());
        out[off + 4..off + 8].copy_from_slice(&pos_f.to_le_bytes());
        out[off + 8..off + 12].copy_from_slice(&norm_f.to_le_bytes());
        active_morph_count += 1;
    }

    let tex_mask = if deform.morph_tex_width > 0 {
        deform.morph_tex_width - 1
    } else {
        0
    };
    let tex_shift = if deform.morph_tex_width > 0 {
        deform.morph_tex_width.trailing_zeros()
    } else {
        0
    };
    out[0..4].copy_from_slice(&active_morph_count.to_le_bytes());
    out[4..8].copy_from_slice(&u32::from(skin_enabled).to_le_bytes());
    out[8..12].copy_from_slice(&tex_mask.to_le_bytes());
    out[12..16].copy_from_slice(&tex_shift.to_le_bytes());

    if skin_enabled && let Some(mats) = skin_mats {
        for (ji, m) in mats.iter().enumerate() {
            let base = 1040 + ji * 48;
            let rows: [[f32; 4]; 3] = [
                [m[0], m[4], m[8], m[12]],
                [m[1], m[5], m[9], m[13]],
                [m[2], m[6], m[10], m[14]],
            ];
            for (ri, row) in rows.iter().enumerate() {
                for (ci, &v) in row.iter().enumerate() {
                    let off = base + ri * 16 + ci * 4;
                    out[off..off + 4].copy_from_slice(&v.to_le_bytes());
                }
            }
        }
    }

    Some(out)
}

/// Validates caller-supplied pre-decoded straight-alpha RGBA8 texture images
/// against `model.images` and `max_total_bytes`.
fn validate_predecoded_model_images(
    model: &Model,
    images: &[Option<DecodedTextureImage>],
    max_total_bytes: usize,
) -> Result<(), ReadError> {
    if images.len() != model.images.len() {
        return Err(ReadError::damaged(format!(
            "pre-decoded texture count ({}) does not match model image count ({})",
            images.len(),
            model.images.len()
        )));
    }
    let mut remaining = max_total_bytes;
    for (idx, maybe_img) in images.iter().enumerate() {
        let Some(img) = maybe_img else {
            continue;
        };
        if img.width == 0 || img.height == 0 {
            return Err(ReadError::damaged(format!(
                "pre-decoded texture {idx} has zero dimension ({}x{})",
                img.width, img.height
            )));
        }
        if img.width > nux_image_codec::MAX_IMAGE_DIMENSION
            || img.height > nux_image_codec::MAX_IMAGE_DIMENSION
        {
            return Err(ReadError::TooLarge);
        }
        let expected_len = usize::try_from(img.width)
            .ok()
            .and_then(|w| {
                usize::try_from(img.height)
                    .ok()
                    .and_then(|h| w.checked_mul(h)?.checked_mul(4))
            })
            .ok_or(ReadError::TooLarge)?;
        if img.pixels.len() != expected_len {
            return Err(ReadError::damaged(format!(
                "pre-decoded texture {idx} buffer length ({}) does not match {}x{} RGBA8 ({expected_len} bytes)",
                img.pixels.len(),
                img.width,
                img.height
            )));
        }
        remaining = remaining
            .checked_sub(expected_len)
            .ok_or(ReadError::TooLarge)?;
    }
    Ok(())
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
    try_bake_model_with_validated_images(model, images)
}

/// Bakes all unique `(mesh, primitive, skin)` geometry streams using
/// caller-supplied pre-decoded straight-alpha RGBA8 textures (indexed 1:1 with
/// `model.images`) under [`MAX_DECODED_TEXTURE_BYTES`], without invoking any
/// software image decoder.
///
/// Each `Some(image)` must have non-zero dimensions within
/// [`nux_image_codec::MAX_IMAGE_DIMENSION`], `pixels.len() == width * height * 4`,
/// and aggregate decoded bytes within [`MAX_DECODED_TEXTURE_BYTES`].
/// `images.len()` must equal `model.images.len()`.
pub fn try_bake_model_with_images(
    model: &Model,
    images: Vec<Option<DecodedTextureImage>>,
) -> Result<BakedScene, ReadError> {
    try_bake_model_with_images_and_budget(model, images, MAX_DECODED_TEXTURE_BYTES)
}

/// Same as [`try_bake_model_with_images`] with a caller-specified aggregate
/// decoded texture byte budget.
pub fn try_bake_model_with_images_and_budget(
    model: &Model,
    images: Vec<Option<DecodedTextureImage>>,
    max_decoded_texture_bytes: usize,
) -> Result<BakedScene, ReadError> {
    validate_predecoded_model_images(model, &images, max_decoded_texture_bytes)?;
    try_bake_model_with_validated_images(model, images)
}

fn try_bake_model_with_validated_images(
    model: &Model,
    images: Vec<Option<DecodedTextureImage>>,
) -> Result<BakedScene, ReadError> {
    let rest_worlds = if model.skins.is_empty() {
        Vec::new()
    } else {
        model.world_matrices(&model.rest_locals())
    };
    let rest_skins: Vec<Vec<Matrix>> = (0..model.skins.len())
        .map(|s| skin_matrices(model, s, &rest_worlds))
        .collect();

    let mut meshes: Vec<BakedMesh> = Vec::new();
    type MeshCacheKey = (usize, usize, Option<usize>, Option<Vec<u32>>);
    let mut mesh_cache_index: HashMap<u64, u32> = HashMap::new();
    let mut mesh_cache_buckets: Vec<Vec<(MeshCacheKey, usize)>> = Vec::new();
    let hash_mesh_key = |k: &MeshCacheKey| -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        k.hash(&mut h);
        h.finish()
    };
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
        let rest_weights = if prim.morph_targets.is_empty() {
            Vec::new()
        } else {
            model.rest_morph_weights(draw.node)
        };
        let has_nonzero_morph =
            !prim.morph_targets.is_empty() && rest_weights.iter().any(|&w| w != 0.0);
        let weights_key = has_nonzero_morph.then(|| {
            rest_weights
                .iter()
                .map(|&w| if w == 0.0 { 0u32 } else { w.to_bits() })
                .collect::<Vec<u32>>()
        });
        let key = (draw.mesh, draw.primitive, draw.skin, weights_key);
        let key_hash = hash_mesh_key(&key);
        let existing_mesh = mesh_cache_index
            .get(&key_hash)
            .and_then(|&bi| mesh_cache_buckets.get(bi as usize))
            .and_then(|bucket| bucket.iter().find(|(k, _)| *k == key).map(|(_, idx)| *idx));
        let mesh_index = if let Some(existing) = existing_mesh {
            existing
        } else {
            let skinning = draw
                .skin
                .and_then(|s| rest_skins.get(s))
                .map(|v| v.as_slice());
            let (vertices, indices, local_center) = bake_primitive_deformed(
                prim,
                has_nonzero_morph.then_some(rest_weights.as_slice()),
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
                rest_has_nonzero_morph: has_nonzero_morph,
                vertices,
                indices,
                local_center,
            });
            if let Some(&bi) = mesh_cache_index.get(&key_hash)
                && let Some(bucket) = mesh_cache_buckets.get_mut(bi as usize)
            {
                bucket.push((key, idx));
            } else if let Ok(bi) = u32::try_from(mesh_cache_buckets.len()) {
                mesh_cache_buckets.push(vec![(key, idx)]);
                mesh_cache_index.insert(key_hash, bi);
            }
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
    let (norm_min, norm_max) = if model.bounds.is_empty() {
        ([-0.5, -0.5, -0.5], [0.5, 0.5, 0.5])
    } else {
        let min = model.bounds.min;
        let max = model.bounds.max;
        (
            [
                (min[0] - center[0]) * norm_scale,
                (min[1] - center[1]) * norm_scale,
                (min[2] - center[2]) * norm_scale,
            ],
            [
                (max[0] - center[0]) * norm_scale,
                (max[1] - center[1]) * norm_scale,
                (max[2] - center[2]) * norm_scale,
            ],
        )
    };

    Ok(BakedScene {
        meshes,
        images,
        draws,
        center,
        radius,
        norm_scale,
        norm_min,
        norm_max,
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
        4 => (
            // Sunset (warm golden-amber key, coral-magenta fill, deep twilight-violet rim)
            [1.0, 0.62, 0.30, 3.2],
            [0.92, 0.38, 0.56, 1.3],
            [0.42, 0.24, 0.68, 1.7],
        ),
        5 => (
            // Neon (electric cyan key, hot magenta fill, deep indigo-blue rim)
            [0.15, 0.92, 1.0, 3.0],
            [1.0, 0.18, 0.72, 1.8],
            [0.25, 0.30, 0.95, 1.6],
        ),
        _ => (
            // Studio (default)
            [1.0, 0.98, 0.95, 3.0],
            [0.82, 0.88, 0.98, 1.2],
            [0.92, 0.96, 1.0, 1.4],
        ),
    }
}

/// Width and height in pixels of the precomputed radial-falloff contact shadow texture.
pub const CONTACT_SHADOW_TEX_SIZE: u32 = 32;
/// Peak center opacity of the ground contact shadow.
pub const CONTACT_SHADOW_PEAK_ALPHA: f32 = 0.42;

/// Generates a tiny 32x32 straight-alpha RGBA8 radial-falloff contact shadow
/// texture (`RGB = (0, 0, 0)`, smooth Gaussian-like alpha peaking at `0.42`
/// in the center and fading strictly to `0` at radius `>= 1.0`).
pub fn contact_shadow_texture_rgba() -> DecodedTextureImage {
    let size = CONTACT_SHADOW_TEX_SIZE;
    let mut pixels = vec![0u8; (size as usize) * (size as usize) * 4];
    let edge = (-3.5_f32).exp();
    let inv_span = 1.0 / (1.0 - edge);
    let half = 0.5 * size as f32;
    for y in 0..size {
        let ny = ((y as f32 + 0.5) / half) - 1.0;
        for x in 0..size {
            let nx = ((x as f32 + 0.5) / half) - 1.0;
            let r2 = nx * nx + ny * ny;
            let alpha = if r2 >= 1.0 {
                0.0
            } else {
                let falloff = ((-3.5_f32 * r2).exp() - edge) * inv_span;
                (CONTACT_SHADOW_PEAK_ALPHA * falloff.clamp(0.0, 1.0)).clamp(0.0, 1.0)
            };
            let idx = ((y * size + x) * 4) as usize;
            pixels[idx] = 0;
            pixels[idx + 1] = 0;
            pixels[idx + 2] = 0;
            pixels[idx + 3] = (alpha * 255.0).round() as u8;
        }
    }
    DecodedTextureImage {
        width: size,
        height: size,
        pixels,
    }
}

/// Builds a horizontal ground contact shadow quad in normalized model space
/// sitting just below `norm_min[1]` (`y = norm_min[1] - 0.003`) and sized
/// slightly wider than the model's XZ footprint (`1.45x` half-extents).
///
/// Returns `(vertices, indices, quad_center)` with CCW winding facing `+Y`.
pub fn contact_shadow_quad(
    norm_min: [f32; 3],
    norm_max: [f32; 3],
) -> (Vec<PbrVertex>, Vec<u32>, [f32; 3]) {
    let y = norm_min[1] - 0.003;
    let cx = 0.5 * (norm_min[0] + norm_max[0]);
    let cz = 0.5 * (norm_min[2] + norm_max[2]);
    let hx = (0.5 * (norm_max[0] - norm_min[0])).max(0.15) * 1.45;
    let hz = (0.5 * (norm_max[2] - norm_min[2])).max(0.15) * 1.45;
    let normal = [0.0, 1.0, 0.0];
    let color = [1.0, 1.0, 1.0, 1.0];
    let vertices = vec![
        PbrVertex {
            position: [cx - hx, y, cz + hz],
            normal,
            uv: [0.0, 1.0],
            color,
            uv1: [0.0, 1.0],
        },
        PbrVertex {
            position: [cx + hx, y, cz + hz],
            normal,
            uv: [1.0, 1.0],
            color,
            uv1: [1.0, 1.0],
        },
        PbrVertex {
            position: [cx + hx, y, cz - hz],
            normal,
            uv: [1.0, 0.0],
            color,
            uv1: [1.0, 0.0],
        },
        PbrVertex {
            position: [cx - hx, y, cz - hz],
            normal,
            uv: [0.0, 0.0],
            color,
            uv1: [0.0, 0.0],
        },
    ];
    let indices = vec![0, 1, 2, 0, 2, 3];
    (vertices, indices, [cx, y, cz])
}

/// Packs a `ModelGlobals` UBO for the ground contact shadow quad: pure black
/// (`exposure = 0.0`, `base_color = [0, 0, 0, 1]`, `alpha_mode = 2` Blend) so
/// the radial alpha texture darkens smoothly without grazing specular glare on
/// any backend or environment preset.
pub fn pack_contact_shadow_ubo(
    view_proj: &Matrix,
    camera_pos: [f32; 3],
    tone_mapping: u8,
    environment_preset: u8,
) -> [u8; MODEL3D_UBO_BYTE_SIZE] {
    pack_model_globals_ubo(
        view_proj,
        &math::IDENTITY,
        camera_pos,
        0.0,
        [0.0, 0.0, 0.0, 1.0],
        [0.0, 0.0, 0.0],
        0.0,
        1.0,
        2,
        0.0,
        tone_mapping,
        environment_preset,
        [0.0, 0.0, 1.0, 1.0],
        [0.0, 0.0, 1.0, 1.0],
        [0.0, 0.0, 1.0, 1.0],
        [0.0, 0.0, 1.0, 1.0],
        [0.0, 0.0, 1.0, 1.0],
        [0.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 0.0],
    )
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
        if nux_image_codec::HAS_BUILT_IN_IMAGE_DECODER {
            let decoded = baked.images[0].as_ref().expect("decoded image");
            assert_eq!((decoded.width, decoded.height), (2, 1));
            #[cfg(not(target_os = "ios"))]
            assert_eq!(
                decoded.pixels, straight_pixels,
                "straight-alpha RGB must not be premultiplied"
            );
            #[cfg(target_os = "ios")]
            assert_eq!(
                decoded.pixels,
                [239, 120, 60, 128, 0, 0, 0, 0],
                "iOS ImageIO premultiplied PNG unpremultiplies back to straight RGBA8"
            );
        } else {
            assert_eq!(baked.images[0], None);
        }

        // Tighter budget (7 bytes) rejects with ReadError::TooLarge.
        assert_eq!(
            try_bake_model_with_texture_budget(&model, 7).unwrap_err(),
            ReadError::TooLarge
        );
    }

    #[test]
    fn extract_encoded_images_and_try_bake_model_with_images_work_without_software_decoders() {
        let mut bin = Vec::new();
        for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
            bin.extend_from_slice(&f.to_le_bytes());
        }
        let straight_pixels = [240u8, 120, 60, 128, 128, 128, 255, 0];
        let png0 = encode_rgba_png(2, 1, &straight_pixels);
        let unused_png = encode_rgba_png(1, 1, &[1, 2, 3, 255]);
        let png0_offset = bin.len();
        bin.extend_from_slice(&png0);
        let unused_offset = bin.len();
        bin.extend_from_slice(&unused_png);

        // Two textures share image 0; image 1 is unreferenced and must be excluded
        // identically by both `read()` and `extract_encoded_images()`.
        let json_str = format!(
            r#"{{
              "asset":{{"version":"2.0"}},
              "buffers":[{{"byteLength":{}}}],
              "bufferViews":[
                {{"buffer":0,"byteOffset":0,"byteLength":36}},
                {{"buffer":0,"byteOffset":{png0_offset},"byteLength":{}}},
                {{"buffer":0,"byteOffset":{unused_offset},"byteLength":{}}}
              ],
              "accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}}],
              "images":[
                {{"name":"albedo","bufferView":1,"mimeType":"image/png"}},
                {{"name":"unused","bufferView":2,"mimeType":"image/png"}}
              ],
              "textures":[
                {{"source":0}},
                {{"source":0}}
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
            png0.len(),
            unused_png.len()
        );
        let glb = wrap_glb(&json_str, &bin);

        let extracted = crate::extract_encoded_images(&glb).expect("extract encoded images");
        let model = crate::read(&glb).expect("read glb");
        assert_eq!(extracted, model.images);
        assert_eq!(extracted.len(), 1);
        assert_eq!(extracted[0].name.as_deref(), Some("albedo"));
        assert_eq!(extracted[0].format, crate::ImageFormat::Png);
        assert_eq!(extracted[0].bytes, png0);

        let predecoded = DecodedTextureImage {
            width: 2,
            height: 1,
            pixels: straight_pixels.to_vec(),
        };
        let baked_injected = try_bake_model_with_images(&model, vec![Some(predecoded.clone())])
            .expect("bake with predecoded images");
        assert_eq!(baked_injected.images, vec![Some(predecoded.clone())]);

        // Geometry, draws, and framing match `try_bake_model` identically; when a
        // built-in decoder is present, decoded images also match bit-for-bit.
        let baked_builtin = try_bake_model(&model).expect("builtin bake");
        assert_eq!(baked_injected.meshes.len(), baked_builtin.meshes.len());
        assert_eq!(
            baked_injected.meshes[0].vertex_bytes(),
            baked_builtin.meshes[0].vertex_bytes()
        );
        assert_eq!(
            baked_injected.meshes[0].index_bytes(),
            baked_builtin.meshes[0].index_bytes()
        );
        assert_eq!(baked_injected.draws.len(), baked_builtin.draws.len());
        assert_eq!(baked_injected.center, baked_builtin.center);
        assert_eq!(baked_injected.radius, baked_builtin.radius);
        assert_eq!(baked_injected.norm_scale, baked_builtin.norm_scale);
        assert_eq!(baked_injected.norm_min, baked_builtin.norm_min);
        assert_eq!(baked_injected.norm_max, baked_builtin.norm_max);
        if nux_image_codec::HAS_BUILT_IN_IMAGE_DECODER {
            #[cfg(not(target_os = "ios"))]
            assert_eq!(baked_injected.images, baked_builtin.images);
            #[cfg(target_os = "ios")]
            assert_eq!(
                baked_builtin.images,
                vec![Some(DecodedTextureImage {
                    width: 2,
                    height: 1,
                    pixels: vec![239, 120, 60, 128, 0, 0, 0, 0],
                })]
            );
        }

        // `None` slot degrades cleanly to fallback texture.
        let baked_none =
            try_bake_model_with_images(&model, vec![None]).expect("None slot succeeds");
        assert_eq!(baked_none.images, vec![None]);

        // Validation rejects mismatched image counts, zero dimensions, wrong byte
        // length, oversized dimensions, and budget exhaustion.
        assert!(matches!(
            try_bake_model_with_images(&model, vec![]),
            Err(ReadError::Damaged { .. })
        ));
        assert!(matches!(
            try_bake_model_with_images(&model, vec![None, None]),
            Err(ReadError::Damaged { .. })
        ));
        assert!(matches!(
            try_bake_model_with_images(
                &model,
                vec![Some(DecodedTextureImage {
                    width: 0,
                    height: 1,
                    pixels: vec![],
                })]
            ),
            Err(ReadError::Damaged { .. })
        ));
        assert!(matches!(
            try_bake_model_with_images(
                &model,
                vec![Some(DecodedTextureImage {
                    width: 2,
                    height: 1,
                    pixels: vec![0; 4],
                })]
            ),
            Err(ReadError::Damaged { .. })
        ));
        assert_eq!(
            try_bake_model_with_images(
                &model,
                vec![Some(DecodedTextureImage {
                    width: nux_image_codec::MAX_IMAGE_DIMENSION + 1,
                    height: 1,
                    pixels: vec![],
                })]
            )
            .unwrap_err(),
            ReadError::TooLarge
        );
        assert_eq!(
            try_bake_model_with_images_and_budget(&model, vec![Some(predecoded)], 7).unwrap_err(),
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

    #[test]
    fn parses_bakes_and_budgets_morph_targets_with_node_override_and_skinning_order() {
        // 3 vertices (base triangle in XY plane, normals along +Z):
        //   v0=(0,0,0), v1=(1,0,0), v2=(0,1,0)
        // Morph target 0:
        //   POSITION deltas: [(0,0,2), (0,0,2), (0,0,2)]
        //   NORMAL deltas:   [(1,0,0), (1,0,0), (1,0,0)]
        //   TANGENT deltas:  [(0,1,0), (0,1,0), (0,1,0)]
        // Mesh default weights: [0.5]
        // Node 0: uses mesh default (weight 0.5 -> z = +1.0)
        // Node 1: overrides with node.weights = [1.0] (-> z = +2.0)
        let mut bin = Vec::new();
        let mut push_vec3s = |vecs: &[[f32; 3]]| -> (usize, usize) {
            let offset = bin.len();
            for v in vecs {
                for f in v {
                    bin.extend_from_slice(&f.to_le_bytes());
                }
            }
            (offset, bin.len() - offset)
        };
        let (pos_off, pos_len) = push_vec3s(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]);
        let (nrm_off, nrm_len) = push_vec3s(&[[0.0, 0.0, 1.0]; 3]);
        let (dp_off, dp_len) = push_vec3s(&[[0.0, 0.0, 2.0]; 3]);
        let (dn_off, dn_len) = push_vec3s(&[[1.0, 0.0, 0.0]; 3]);
        let (dt_off, dt_len) = push_vec3s(&[[0.0, 1.0, 0.0]; 3]);

        let json_str = format!(
            r#"{{
              "asset":{{"version":"2.0"}},
              "buffers":[{{"byteLength":{}}}],
              "bufferViews":[
                {{"buffer":0,"byteOffset":{pos_off},"byteLength":{pos_len}}},
                {{"buffer":0,"byteOffset":{nrm_off},"byteLength":{nrm_len}}},
                {{"buffer":0,"byteOffset":{dp_off},"byteLength":{dp_len}}},
                {{"buffer":0,"byteOffset":{dn_off},"byteLength":{dn_len}}},
                {{"buffer":0,"byteOffset":{dt_off},"byteLength":{dt_len}}}
              ],
              "accessors":[
                {{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}},
                {{"bufferView":1,"componentType":5126,"count":3,"type":"VEC3"}},
                {{"bufferView":2,"componentType":5126,"count":3,"type":"VEC3"}},
                {{"bufferView":3,"componentType":5126,"count":3,"type":"VEC3"}},
                {{"bufferView":4,"componentType":5126,"count":3,"type":"VEC3"}}
              ],
              "meshes":[{{
                "weights":[0.5],
                "primitives":[{{
                  "attributes":{{"POSITION":0,"NORMAL":1}},
                  "targets":[{{"POSITION":2,"NORMAL":3,"TANGENT":4}}]
                }}]
              }}],
              "nodes":[
                {{"mesh":0}},
                {{"mesh":0,"weights":[1.0]}}
              ],
              "scenes":[{{"nodes":[0,1]}}],
              "scene":0
            }}"#,
            bin.len()
        );
        let glb = wrap_glb(&json_str, &bin);
        let model = crate::read(&glb).expect("read morph GLB");
        assert_eq!(model.meshes[0].weights, vec![0.5]);
        assert_eq!(model.nodes[0].weights, None);
        assert_eq!(model.nodes[1].weights, Some(vec![1.0]));
        let prim = &model.meshes[0].primitives[0];
        assert_eq!(prim.morph_target_count(), 1);
        assert!(prim.morph_targets[0].positions.is_some());
        assert!(prim.morph_targets[0].normals.is_some());
        assert!(prim.morph_targets[0].tangents.is_some());
        // Rest bounds include both node 0 (z=1.0) and node 1 (z=2.0).
        assert!((model.bounds.min[2] - 1.0).abs() < 1e-5);
        assert!((model.bounds.max[2] - 2.0).abs() < 1e-5);

        // Two nodes with different node.weights produce 2 distinct baked meshes.
        let baked = try_bake_model(&model).expect("bake morph GLB");
        assert_eq!(baked.meshes.len(), 2);
        assert!((baked.meshes[0].vertices[0].position[2] - 1.0).abs() < 1e-5);
        assert!((baked.meshes[1].vertices[0].position[2] - 2.0).abs() < 1e-5);
        // Normal on node 1: normalize((0,0,1) + 1.0 * (1,0,0)) = (0.7071, 0, 0.7071).
        let inv_sqrt2 = std::f32::consts::FRAC_1_SQRT_2;
        assert!((baked.meshes[1].vertices[0].normal[0] - inv_sqrt2).abs() < 1e-4);
        assert!((baked.meshes[1].vertices[0].normal[2] - inv_sqrt2).abs() < 1e-4);

        // Verify `apply_morph_target_deltas` blends and re-normalizes tangent xyz while preserving handedness w.
        let (_, _, morphed_tangent) = apply_morph_target_deltas(
            0,
            &[(&prim.morph_targets[0], 1.0)],
            [0.0, 0.0, 0.0],
            Some([0.0, 0.0, 1.0]),
            Some([1.0, 0.0, 0.0, -1.0]),
        );
        let mt = morphed_tangent.expect("morphed tangent");
        assert!((mt[0] - inv_sqrt2).abs() < 1e-4);
        assert!((mt[1] - inv_sqrt2).abs() < 1e-4);
        assert_eq!(mt[3], -1.0, "tangent handedness w must be preserved");

        // Verify morph deltas apply BEFORE skinning (90-deg rotation around Y maps +Z -> +X):
        // Base v0=(0,0,0), morph w=1.0 -> (0,0,2), then rotate +90deg around Y -> (+2,0,0).
        // (If morph were wrongly applied after skinning, result would stay (0,0,2)!)
        let mut skinned_prim = prim.clone();
        skinned_prim.influences = vec![crate::Influences {
            joints: std::sync::Arc::from([[0u16, 0, 0, 0]; 3]),
            weights: std::sync::Arc::from([[1.0f32, 0.0, 0.0, 0.0]; 3]),
        }];
        // Column-major +90deg Y rotation: col0=(0,0,-1), col1=(0,1,0), col2=(1,0,0)
        let rot_y_90: Matrix = [
            0.0, 0.0, -1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ];
        let (deformed, _, _) = bake_primitive_deformed(
            &skinned_prim,
            Some(&[1.0]),
            Some(&[rot_y_90]),
            MAX_BAKED_VERTICES,
            MAX_BAKED_INDICES,
        )
        .expect("bake morphed + skinned");
        assert!(
            (deformed[0].position[0] - 2.0).abs() < 1e-4,
            "{:?}",
            deformed[0].position
        );
        assert!(
            deformed[0].position[2].abs() < 1e-4,
            "{:?}",
            deformed[0].position
        );

        // Un-normalled morphed primitive synthesizes accurate flat normal from morphed vertices.
        let mut unnormalled = prim.clone();
        unnormalled.normals = None;
        unnormalled.morph_targets = vec![crate::MorphTarget {
            // Tilt v2 from (0,1,0) to (0,1,1) -> normal rotates from (0,0,1) toward (0,-1,1).
            positions: Some(std::sync::Arc::from([
                [0.0, 0.0, 0.0],
                [0.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
            ])),
            normals: None,
            tangents: None,
        }];
        let (flat_verts, _, _) = bake_primitive_deformed(
            &unnormalled,
            Some(&[1.0]),
            None,
            MAX_BAKED_VERTICES,
            MAX_BAKED_INDICES,
        )
        .expect("bake unnormalled morphed");
        assert!((flat_verts[0].normal[1] + inv_sqrt2).abs() < 1e-4);
        assert!((flat_verts[0].normal[2] - inv_sqrt2).abs() < 1e-4);

        // Rejects mismatched morph target accessor count cleanly.
        let bad_count_json = format!(
            r#"{{
              "asset":{{"version":"2.0"}},
              "buffers":[{{"byteLength":{}}}],
              "bufferViews":[
                {{"buffer":0,"byteOffset":{pos_off},"byteLength":{pos_len}}},
                {{"buffer":0,"byteOffset":{dp_off},"byteLength":24}}
              ],
              "accessors":[
                {{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}},
                {{"bufferView":1,"componentType":5126,"count":2,"type":"VEC3"}}
              ],
              "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"targets":[{{"POSITION":1}}]}}]}}],
              "nodes":[{{"mesh":0}}],
              "scenes":[{{"nodes":[0]}}],
              "scene":0
            }}"#,
            bin.len()
        );
        let bad_glb = wrap_glb(&bad_count_json, &bin);
        assert!(matches!(
            crate::read(&bad_glb),
            Err(ReadError::Damaged { .. })
        ));

        // Rejects non-finite morph target delta cleanly.
        let mut nan_bin = bin.clone();
        nan_bin[dp_off..dp_off + 4].copy_from_slice(&f32::NAN.to_le_bytes());
        let nan_glb = wrap_glb(&json_str, &nan_bin);
        assert!(matches!(
            crate::read(&nan_glb),
            Err(ReadError::Damaged { .. })
        ));

        // Rejects more than MAX_MORPH_TARGETS_PER_PRIMITIVE targets cleanly.
        let too_many_targets = std::iter::repeat_n(
            r#"{"POSITION":2}"#,
            crate::MAX_MORPH_TARGETS_PER_PRIMITIVE + 1,
        )
        .collect::<Vec<_>>()
        .join(",");
        let oversized_json = format!(
            r#"{{
              "asset":{{"version":"2.0"}},
              "buffers":[{{"byteLength":{}}}],
              "bufferViews":[
                {{"buffer":0,"byteOffset":{pos_off},"byteLength":{pos_len}}},
                {{"buffer":0,"byteOffset":{nrm_off},"byteLength":{nrm_len}}},
                {{"buffer":0,"byteOffset":{dp_off},"byteLength":{dp_len}}}
              ],
              "accessors":[
                {{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}},
                {{"bufferView":1,"componentType":5126,"count":3,"type":"VEC3"}},
                {{"bufferView":2,"componentType":5126,"count":3,"type":"VEC3"}}
              ],
              "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"targets":[{too_many_targets}]}}]}}],
              "nodes":[{{"mesh":0}}],
              "scenes":[{{"nodes":[0]}}],
              "scene":0
            }}"#,
            bin.len()
        );
        let oversized_glb = wrap_glb(&oversized_json, &bin);
        assert_eq!(crate::read(&oversized_glb), Err(ReadError::TooLarge));
    }

    #[test]
    fn environment_presets_sunset_and_neon_and_contact_shadow_helpers() {
        // Existing presets 0..=3 stay unchanged, Sunset (4) and Neon (5) are distinct.
        let studio = environment_rig(0);
        let warm = environment_rig(1);
        let cool = environment_rig(2);
        let dark = environment_rig(3);
        let sunset = environment_rig(4);
        let neon = environment_rig(5);
        assert_ne!(sunset, studio);
        assert_ne!(sunset, warm);
        assert_ne!(neon, studio);
        assert_ne!(neon, cool);
        assert_ne!(neon, dark);
        assert_ne!(sunset, neon);
        // Sunset key is warm golden-amber (R > G > B), rim is twilight violet (B > G).
        assert!(sunset.0[0] > sunset.0[1] && sunset.0[1] > sunset.0[2]);
        assert!(sunset.2[2] > sunset.2[1]);
        // Neon key is electric cyan (B,G >> R), fill is hot magenta (R,B >> G).
        assert!(neon.0[2] > neon.0[0] && neon.0[1] > neon.0[0]);
        assert!(neon.1[0] > neon.1[1] && neon.1[2] > neon.1[1]);

        // Contact shadow texture: 32x32, RGB=(0,0,0), peak center alpha ~0.42, corners strictly 0.
        let tex = contact_shadow_texture_rgba();
        assert_eq!(tex.width, CONTACT_SHADOW_TEX_SIZE);
        assert_eq!(tex.height, CONTACT_SHADOW_TEX_SIZE);
        assert_eq!(tex.pixels.len(), (32 * 32 * 4) as usize);
        for chunk in tex.pixels.chunks_exact(4) {
            assert_eq!(&chunk[0..3], &[0, 0, 0]);
        }
        let center_idx = ((16 * 32 + 16) * 4) as usize;
        let center_alpha = tex.pixels[center_idx + 3];
        assert!(
            (100..=112).contains(&center_alpha),
            "expected center alpha near 107 (0.42*255), got {center_alpha}"
        );
        // All four corners have alpha == 0 (no quad border seam).
        for (cx, cy) in [(0, 0), (31, 0), (0, 31), (31, 31)] {
            assert_eq!(tex.pixels[((cy * 32 + cx) * 4 + 3) as usize], 0);
        }

        // Contact shadow quad sits at y = norm_min[1] - 0.003 with +Y normal and 1.45x XZ footprint.
        let (verts, idxs, center) = contact_shadow_quad([-0.4, -0.5, -0.2], [0.4, 0.5, 0.2]);
        assert_eq!(verts.len(), 4);
        assert_eq!(idxs, vec![0, 1, 2, 0, 2, 3]);
        assert!((center[1] - (-0.503)).abs() < 1e-5);
        for v in &verts {
            assert!((v.position[1] - (-0.503)).abs() < 1e-5);
            assert_eq!(v.normal, [0.0, 1.0, 0.0]);
        }
        // UBO uses exposure = 0.0 and alpha_mode = 2 (Blend) so shadow is pure black radial alpha.
        let (vp, eye) = orbit_camera_view_proj(0.0, 20.0, 2.5, 35.0, 1.0);
        let ubo = pack_contact_shadow_ubo(&vp, eye, 0, 4);
        let read_f32 =
            |slot: usize| f32::from_le_bytes(ubo[slot * 4..slot * 4 + 4].try_into().unwrap());
        assert_eq!(read_f32(35), 0.0, "shadow exposure must be 0.0");
        assert_eq!(read_f32(47), 2.0, "shadow alpha_mode must be 2 (Blend)");
    }

    // Valid 2x1 straight-alpha lossless WebP (`VP8L`) encoding exact RGBA pixels:
    // pixel 0 = (240, 120, 60, 128), pixel 1 = (128, 128, 255, 0) (non-zero RGB at alpha=0).
    const VALID_2X1_STRAIGHT_WEBP: &[u8] = &[
        0x52, 0x49, 0x46, 0x46, 0x22, 0x00, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50, 0x38,
        0x4c, 0x15, 0x00, 0x00, 0x00, 0x2f, 0x01, 0x00, 0x00, 0x10, 0x0f, 0x70, 0x04, 0xbc, 0x43,
        0xc2, 0x9f, 0x67, 0xb8, 0x80, 0x31, 0xa2, 0x02, 0x11, 0xfd, 0x0f, 0x00,
    ];
    const VALID_2X1_STRAIGHT_PIXELS: [u8; 8] = [240, 120, 60, 128, 128, 128, 255, 0];

    // Valid 2x2 lossy VP8 WebP fixture.
    const VALID_2X2_LOSSY_WEBP: &[u8] = &[
        0x52, 0x49, 0x46, 0x46, 0x3c, 0x00, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50, 0x38,
        0x20, 0x30, 0x00, 0x00, 0x00, 0xd0, 0x01, 0x00, 0x9d, 0x01, 0x2a, 0x02, 0x00, 0x02, 0x00,
        0x02, 0x00, 0x34, 0x25, 0xa0, 0x02, 0x74, 0xba, 0x01, 0xf8, 0x00, 0x03, 0xb0, 0x00, 0xfe,
        0xf0, 0xc4, 0x0b, 0xff, 0x20, 0xb9, 0x61, 0x75, 0xc8, 0xd7, 0xff, 0x20, 0x3f, 0xe4, 0x07,
        0xfc, 0x80, 0xff, 0xf8, 0xf2, 0x00, 0x00, 0x00,
    ];

    fn minimal_triangle_bin() -> Vec<u8> {
        let mut bin = Vec::new();
        for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
            bin.extend_from_slice(&f.to_le_bytes());
        }
        bin
    }

    #[test]
    fn reads_and_bakes_ext_texture_webp_required_without_fallback_source() {
        // 1. `extensionsRequired: ["EXT_texture_webp"]`, `texture.source` omitted, explicit `image/webp`.
        let mut bin = minimal_triangle_bin();
        let webp_offset = bin.len();
        bin.extend_from_slice(VALID_2X1_STRAIGHT_WEBP);
        let json_required = format!(
            r#"{{
              "asset":{{"version":"2.0"}},
              "extensionsUsed":["EXT_texture_webp"],
              "extensionsRequired":["EXT_texture_webp"],
              "buffers":[{{"byteLength":{}}}],
              "bufferViews":[
                {{"buffer":0,"byteOffset":0,"byteLength":36}},
                {{"buffer":0,"byteOffset":{webp_offset},"byteLength":{}}}
              ],
              "accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}}],
              "images":[{{"name":"albedo_webp","bufferView":1,"mimeType":"image/webp"}}],
              "textures":[
                {{"extensions":{{"EXT_texture_webp":{{"source":0}}}}}},
                {{"extensions":{{"EXT_texture_webp":{{"source":0}}}}}}
              ],
              "materials":[{{
                "pbrMetallicRoughness":{{"baseColorTexture":{{"index":0}}}},
                "emissiveTexture":{{"index":1}}
              }}],
              "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"material":0}}]}}],
              "nodes":[{{"mesh":0}}],
              "scenes":[{{"nodes":[0]}}],
              "scene":0
            }}"#,
            bin.len(),
            VALID_2X1_STRAIGHT_WEBP.len()
        );
        let glb = wrap_glb(&json_required, &bin);
        let model = crate::read(&glb).expect("EXT_texture_webp required GLB must read");
        assert_eq!(model.textures.len(), 2);
        assert_eq!(
            model.images.len(),
            1,
            "shared WebP image must be deduplicated"
        );
        assert_eq!(model.images[0].name.as_deref(), Some("albedo_webp"));
        assert_eq!(model.images[0].format, crate::ImageFormat::WebP);
        assert_eq!(model.images[0].format.mime_type(), "image/webp");
        assert_eq!(model.images[0].bytes, VALID_2X1_STRAIGHT_WEBP);
        assert_eq!(
            crate::extract_encoded_images(&glb).expect("extract WebP images"),
            model.images
        );

        let baked = try_bake_model_with_texture_budget(&model, 8)
            .expect("deduplicated 2x1 WebP fits 8-byte budget");
        assert_eq!(baked.images.len(), 1);
        if nux_image_codec::HAS_BUILT_IN_IMAGE_DECODER {
            let decoded = baked.images[0].as_ref().expect("decoded WebP texture");
            assert_eq!((decoded.width, decoded.height), (2, 1));
            assert_eq!(
                decoded.pixels, VALID_2X1_STRAIGHT_PIXELS,
                "WebP straight-alpha RGBA8 pixels must be preserved without premultiplication"
            );
        } else {
            assert_eq!(baked.images[0], None);
        }
        assert_eq!(
            try_bake_model_with_texture_budget(&model, 7).unwrap_err(),
            ReadError::TooLarge
        );

        // 2. Omitted `mimeType` (RIFF+WEBP magic bytes decide) + direct `texture.source` pointing to WebP.
        let json_omitted_mime = format!(
            r#"{{
              "asset":{{"version":"2.0"}},
              "buffers":[{{"byteLength":{}}}],
              "bufferViews":[
                {{"buffer":0,"byteOffset":0,"byteLength":36}},
                {{"buffer":0,"byteOffset":{webp_offset},"byteLength":{}}}
              ],
              "accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}}],
              "images":[{{"bufferView":1}}],
              "textures":[{{"source":0}}],
              "materials":[{{"pbrMetallicRoughness":{{"baseColorTexture":{{"index":0}}}}}}],
              "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"material":0}}]}}],
              "nodes":[{{"mesh":0}}],
              "scenes":[{{"nodes":[0]}}],
              "scene":0
            }}"#,
            bin.len(),
            VALID_2X1_STRAIGHT_WEBP.len()
        );
        let glb_omitted = wrap_glb(&json_omitted_mime, &bin);
        let model_omitted = crate::read(&glb_omitted).expect("WebP without mimeType must read");
        assert_eq!(model_omitted.images[0].format, crate::ImageFormat::WebP);
        let baked_omitted = try_bake_model(&model_omitted).expect("bake WebP without mimeType");
        if nux_image_codec::HAS_BUILT_IN_IMAGE_DECODER {
            assert_eq!(
                baked_omitted.images[0].as_ref().expect("decoded").pixels,
                VALID_2X1_STRAIGHT_PIXELS
            );
        }

        // 3. Lossy 2x2 VP8 WebP via `EXT_texture_webp` (with unknown `extras` skipped) reads & decodes.
        let mut bin_lossy = minimal_triangle_bin();
        let lossy_off = bin_lossy.len();
        bin_lossy.extend_from_slice(VALID_2X2_LOSSY_WEBP);
        let json_lossy = format!(
            r#"{{
              "asset":{{"version":"2.0"}},
              "extensionsRequired":["EXT_texture_webp"],
              "buffers":[{{"byteLength":{}}}],
              "bufferViews":[
                {{"buffer":0,"byteOffset":0,"byteLength":36}},
                {{"buffer":0,"byteOffset":{lossy_off},"byteLength":{}}}
              ],
              "accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}}],
              "images":[{{"bufferView":1,"mimeType":"image/webp"}}],
              "textures":[{{"extensions":{{"EXT_texture_webp":{{"source":0,"extras":{{"hint":"lossy"}}}}}}}}],
              "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}}}}]}}],
              "nodes":[{{"mesh":0}}],
              "scenes":[{{"nodes":[0]}}],
              "scene":0
            }}"#,
            bin_lossy.len(),
            VALID_2X2_LOSSY_WEBP.len()
        );
        let model_lossy = crate::read(&wrap_glb(&json_lossy, &bin_lossy)).expect("lossy WebP GLB");
        assert_eq!(model_lossy.images[0].format, crate::ImageFormat::WebP);
        let baked_lossy = try_bake_model(&model_lossy).expect("bake lossy WebP GLB");
        if nux_image_codec::HAS_BUILT_IN_IMAGE_DECODER {
            let decoded = baked_lossy.images[0].as_ref().expect("lossy WebP decoded");
            assert_eq!((decoded.width, decoded.height), (2, 2));
            assert!(decoded.pixels.chunks_exact(4).all(|px| px[3] == 255));
        }

        // 4. Embedded `data:image/webp;base64,...` URI (no `bufferView`, no `mimeType`) reads & decodes.
        let bin_tri = minimal_triangle_bin();
        // Standard base64 of `VALID_2X1_STRAIGHT_WEBP`.
        const VALID_2X1_WEBP_B64: &str =
            "UklGRiIAAABXRUJQVlA4TBUAAAAvAQAAEA9wBLxDwp9nuIAxogIR/Q8A";
        let json_data_uri = format!(
            r#"{{
              "asset":{{"version":"2.0"}},
              "extensionsRequired":["EXT_texture_webp"],
              "buffers":[{{"byteLength":{}}}],
              "bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}}],
              "accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}}],
              "images":[{{"uri":"data:image/webp;base64,{VALID_2X1_WEBP_B64}"}}],
              "textures":[{{"extensions":{{"EXT_texture_webp":{{"source":0}}}}}}],
              "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}}}}]}}],
              "nodes":[{{"mesh":0}}],
              "scenes":[{{"nodes":[0]}}],
              "scene":0
            }}"#,
            bin_tri.len()
        );
        let model_uri =
            crate::read(&wrap_glb(&json_data_uri, &bin_tri)).expect("data URI WebP GLB");
        assert_eq!(model_uri.images[0].format, crate::ImageFormat::WebP);
        assert_eq!(model_uri.images[0].bytes, VALID_2X1_STRAIGHT_WEBP);
        let baked_uri = try_bake_model(&model_uri).expect("bake data URI WebP GLB");
        if nux_image_codec::HAS_BUILT_IN_IMAGE_DECODER {
            assert_eq!(
                baked_uri.images[0].as_ref().expect("decoded data URI WebP").pixels,
                VALID_2X1_STRAIGHT_PIXELS
            );
        }
    }

    #[test]
    fn prefers_ext_texture_webp_over_fallback_source_and_falls_back_when_omitted() {
        let mut bin = minimal_triangle_bin();
        let png_pixels = [10u8, 20, 30, 255];
        let png = encode_rgba_png(1, 1, &png_pixels);
        let png_offset = bin.len();
        bin.extend_from_slice(&png);
        let webp_offset = bin.len();
        bin.extend_from_slice(VALID_2X1_STRAIGHT_WEBP);

        // 1. Both fallback `texture.source` (PNG) and `EXT_texture_webp.source` (WebP) present:
        //    must prefer WebP and skip reading the unused fallback PNG image.
        let json_prefer = format!(
            r#"{{
              "asset":{{"version":"2.0"}},
              "extensionsUsed":["EXT_texture_webp"],
              "buffers":[{{"byteLength":{}}}],
              "bufferViews":[
                {{"buffer":0,"byteOffset":0,"byteLength":36}},
                {{"buffer":0,"byteOffset":{png_offset},"byteLength":{}}},
                {{"buffer":0,"byteOffset":{webp_offset},"byteLength":{}}}
              ],
              "accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}}],
              "images":[
                {{"name":"fallback_png","bufferView":1,"mimeType":"image/png"}},
                {{"name":"primary_webp","bufferView":2,"mimeType":"image/webp"}}
              ],
              "textures":[{{
                "source":0,
                "extensions":{{"EXT_texture_webp":{{"source":1}}}}
              }}],
              "materials":[{{"pbrMetallicRoughness":{{"baseColorTexture":{{"index":0}}}}}}],
              "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"material":0}}]}}],
              "nodes":[{{"mesh":0}}],
              "scenes":[{{"nodes":[0]}}],
              "scene":0
            }}"#,
            bin.len(),
            png.len(),
            VALID_2X1_STRAIGHT_WEBP.len()
        );
        let model_prefer = crate::read(&wrap_glb(&json_prefer, &bin)).expect("read dual-source GLB");
        assert_eq!(
            model_prefer.images.len(),
            1,
            "unused PNG fallback must not be loaded when EXT_texture_webp resolves"
        );
        assert_eq!(model_prefer.images[0].name.as_deref(), Some("primary_webp"));
        assert_eq!(model_prefer.images[0].format, crate::ImageFormat::WebP);
        let baked_prefer = try_bake_model(&model_prefer).expect("bake dual-source GLB");
        if nux_image_codec::HAS_BUILT_IN_IMAGE_DECODER {
            assert_eq!(
                baked_prefer.images[0].as_ref().expect("decoded WebP").pixels,
                VALID_2X1_STRAIGHT_PIXELS
            );
        }

        // 2. `EXT_texture_webp` present without `source` falls back to `texture.source` (PNG).
        let json_fallback = format!(
            r#"{{
              "asset":{{"version":"2.0"}},
              "extensionsUsed":["EXT_texture_webp"],
              "buffers":[{{"byteLength":{}}}],
              "bufferViews":[
                {{"buffer":0,"byteOffset":0,"byteLength":36}},
                {{"buffer":0,"byteOffset":{png_offset},"byteLength":{}}}
              ],
              "accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}}],
              "images":[{{"name":"fallback_png","bufferView":1,"mimeType":"image/png"}}],
              "textures":[{{
                "source":0,
                "extensions":{{"EXT_texture_webp":{{}}}}
              }}],
              "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}}}}]}}],
              "nodes":[{{"mesh":0}}],
              "scenes":[{{"nodes":[0]}}],
              "scene":0
            }}"#,
            bin.len(),
            png.len()
        );
        let model_fallback =
            crate::read(&wrap_glb(&json_fallback, &bin)).expect("fallback to texture.source");
        assert_eq!(model_fallback.images.len(), 1);
        assert_eq!(model_fallback.images[0].format, crate::ImageFormat::Png);
        let baked_fallback = try_bake_model(&model_fallback).expect("bake fallback PNG");
        if nux_image_codec::HAS_BUILT_IN_IMAGE_DECODER {
            assert_eq!(
                baked_fallback.images[0].as_ref().expect("decoded PNG").pixels,
                png_pixels
            );
        }

        // 3. Texture with BOTH `KHR_texture_basisu` and `EXT_texture_webp` (no `texture.source`)
        //    resolves via `EXT_texture_webp`, whereas `KHR_texture_basisu` alone still returns Basis.
        let json_basisu_and_webp = format!(
            r#"{{
              "asset":{{"version":"2.0"}},
              "extensionsUsed":["KHR_texture_basisu","EXT_texture_webp"],
              "buffers":[{{"byteLength":{}}}],
              "bufferViews":[
                {{"buffer":0,"byteOffset":0,"byteLength":36}},
                {{"buffer":0,"byteOffset":{webp_offset},"byteLength":{}}}
              ],
              "accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}}],
              "images":[{{"bufferView":1,"mimeType":"image/webp"}}],
              "textures":[{{
                "extensions":{{
                  "KHR_texture_basisu":{{"source":0}},
                  "EXT_texture_webp":{{"source":0}}
                }}
              }}],
              "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}}}}]}}],
              "nodes":[{{"mesh":0}}],
              "scenes":[{{"nodes":[0]}}],
              "scene":0
            }}"#,
            bin.len(),
            VALID_2X1_STRAIGHT_WEBP.len()
        );
        let model_both =
            crate::read(&wrap_glb(&json_basisu_and_webp, &bin)).expect("WebP wins over Basis");
        assert_eq!(model_both.images[0].format, crate::ImageFormat::WebP);

        let json_basisu_only = format!(
            r#"{{
              "asset":{{"version":"2.0"}},
              "buffers":[{{"byteLength":{}}}],
              "bufferViews":[
                {{"buffer":0,"byteOffset":0,"byteLength":36}},
                {{"buffer":0,"byteOffset":{webp_offset},"byteLength":{}}}
              ],
              "accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}}],
              "images":[{{"bufferView":1}}],
              "textures":[{{"extensions":{{"KHR_texture_basisu":{{"source":0}}}}}}],
              "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}}}}]}}],
              "nodes":[{{"mesh":0}}],
              "scenes":[{{"nodes":[0]}}],
              "scene":0
            }}"#,
            bin.len(),
            VALID_2X1_STRAIGHT_WEBP.len()
        );
        assert_eq!(
            crate::read(&wrap_glb(&json_basisu_only, &bin)).unwrap_err(),
            ReadError::Basis
        );
    }

    #[test]
    fn rejects_malformed_and_oversized_webp_textures_without_oom() {
        let make_webp_glb = |img_bytes: &[u8], texture_json: &str| -> Vec<u8> {
            let mut bin = minimal_triangle_bin();
            let img_offset = bin.len();
            bin.extend_from_slice(img_bytes);
            let json_str = format!(
                r#"{{
                  "asset":{{"version":"2.0"}},
                  "extensionsRequired":["EXT_texture_webp"],
                  "buffers":[{{"byteLength":{}}}],
                  "bufferViews":[
                    {{"buffer":0,"byteOffset":0,"byteLength":36}},
                    {{"buffer":0,"byteOffset":{img_offset},"byteLength":{}}}
                  ],
                  "accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}}],
                  "images":[{{"bufferView":1,"mimeType":"image/webp"}}],
                  "textures":[{texture_json}],
                  "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}}}}]}}],
                  "nodes":[{{"mesh":0}}],
                  "scenes":[{{"nodes":[0]}}],
                  "scene":0
                }}"#,
                bin.len(),
                img_bytes.len()
            );
            wrap_glb(&json_str, &bin)
        };

        // 1. Malformed `EXT_texture_webp` shapes & out-of-bounds indices.
        for bad_tex in [
            r#"{"extensions":{"EXT_texture_webp":{"source":"0"}}}"#,
            r#"{"extensions":{"EXT_texture_webp":{"source":-1}}}"#,
            r#"{"extensions":{"EXT_texture_webp":123}}"#,
            r#"{"extensions":{"EXT_texture_webp":{"source":99}}}"#,
            r#"{"source":99,"extensions":{"EXT_texture_webp":{"source":0}}}"#,
            r#"{"extensions":{"EXT_texture_webp":{}}}"#,
        ] {
            let glb = make_webp_glb(VALID_2X1_STRAIGHT_WEBP, bad_tex);
            assert!(
                matches!(crate::read(&glb), Err(ReadError::Damaged { .. })),
                "expected Damaged for {bad_tex}, got {:?}",
                crate::read(&glb)
            );
        }

        // 2. Non-image bytes declared as `image/webp` fail with `UnsupportedImage`.
        let garbage_glb = make_webp_glb(
            b"not a webp image at all",
            r#"{"extensions":{"EXT_texture_webp":{"source":0}}}"#,
        );
        assert_eq!(
            crate::read(&garbage_glb).unwrap_err(),
            ReadError::UnsupportedImage
        );

        // 3. Malformed RIFF+WEBP containers fail cleanly during `read()` without panic.
        let mut truncated_riff = VALID_2X1_STRAIGHT_WEBP.to_vec();
        truncated_riff.truncate(16);
        let bad_vp8l_sig: &[u8] = &[
            b'R', b'I', b'F', b'F', 18, 0, 0, 0, b'W', b'E', b'B', b'P', b'V', b'P', b'8', b'L',
            5, 0, 0, 0, 0xff, 0x01, 0x00, 0x00, 0x10, 0x00,
        ];
        let unknown_fourcc: &[u8] = &[
            b'R', b'I', b'F', b'F', 16, 0, 0, 0, b'W', b'E', b'B', b'P', b'J', b'U', b'N', b'K',
            4, 0, 0, 0, 0, 0, 0, 0,
        ];
        for bad_bytes in [
            b"RIFF\x04\x00\x00\x00WEBP".as_slice(),
            truncated_riff.as_slice(),
            bad_vp8l_sig,
            unknown_fourcc,
        ] {
            let glb = make_webp_glb(
                bad_bytes,
                r#"{"extensions":{"EXT_texture_webp":{"source":0}}}"#,
            );
            assert!(
                matches!(crate::read(&glb), Err(ReadError::Damaged { .. })),
                "malformed WebP must fail with Damaged"
            );
        }

        // 4. Incomplete VP8X (no image chunk) degrades cleanly during bake without panic.
        let vp8x_no_image: &[u8] = &[
            b'R', b'I', b'F', b'F', 22, 0, 0, 0, b'W', b'E', b'B', b'P', b'V', b'P', b'8', b'X',
            10, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 1, 0, 0,
        ];
        let model_no_img = crate::read(&make_webp_glb(
            vp8x_no_image,
            r#"{"extensions":{"EXT_texture_webp":{"source":0}}}"#,
        ))
        .expect("VP8X header reads");
        let baked_no_img = try_bake_model(&model_no_img).expect("incomplete VP8X degrades safely");
        assert_eq!(baked_no_img.images, vec![None]);

        // 5. Oversized 4097x4097 VP8L WebP (~67.1 MiB > 64 MiB MAX_DECODED_TEXTURE_BYTES)
        //    and 8193x1 VP8X WebP (> MAX_IMAGE_DIMENSION) both reject with TooLarge without OOM.
        let mut bomb_vp8l = VALID_2X1_STRAIGHT_WEBP.to_vec();
        let dim_4096 = 4097u32 - 1;
        bomb_vp8l[21..25].copy_from_slice(&((dim_4096 << 14) | dim_4096).to_le_bytes());
        let model_bomb = crate::read(&make_webp_glb(
            &bomb_vp8l,
            r#"{"extensions":{"EXT_texture_webp":{"source":0}}}"#,
        ))
        .expect("oversized VP8L header reads");
        assert_eq!(
            try_bake_model(&model_bomb).unwrap_err(),
            ReadError::TooLarge
        );

        let w_8192 = nux_image_codec::MAX_IMAGE_DIMENSION; // stored as width - 1 => width = 8193
        let w_bytes = w_8192.to_le_bytes();
        let wide_vp8x: [u8; 30] = [
            b'R', b'I', b'F', b'F', 22, 0, 0, 0, b'W', b'E', b'B', b'P', b'V', b'P', b'8', b'X',
            10, 0, 0, 0, 0, 0, 0, 0, w_bytes[0], w_bytes[1], w_bytes[2], 0, 0, 0,
        ];
        let model_wide = crate::read(&make_webp_glb(
            &wide_vp8x,
            r#"{"extensions":{"EXT_texture_webp":{"source":0}}}"#,
        ))
        .expect("oversized VP8X header reads");
        assert_eq!(
            try_bake_model(&model_wide).unwrap_err(),
            ReadError::TooLarge
        );
    }

    #[test]
    fn gpu_deform_packing_matches_cpu_bake_for_morphs_skinning_and_combined() {
        use crate::model::{
            Draw, Influences, Mesh, Model, MorphTarget, Node, Primitive, Skin, Transform,
        };
        use std::sync::Arc;
        let id_node = |name: Option<&str>, mesh: Option<usize>, skin: Option<usize>| Node {
            name: name.map(str::to_owned),
            parent: None,
            children: Vec::new(),
            transform: Transform::Matrix(math::IDENTITY),
            mesh,
            skin,
            weights: None,
        };

        // Exact WGSL `vs_main_deformed` reference evaluator reading directly from
        // the packed `GpuPrimitiveDeformData` + `pack_gpu_deform_ubo` buffers.
        let eval_wgsl_deformed = |deform: &GpuPrimitiveDeformData,
                                  base_vb: &[u8],
                                  ubo: &[u8; GPU_DEFORM_UBO_BYTE_SIZE]|
         -> Vec<([f32; 3], [f32; 3])> {
            let read_u32 = |buf: &[u8], off: usize| -> u32 {
                u32::from_le_bytes(buf[off..off + 4].try_into().unwrap())
            };
            let read_f32 = |buf: &[u8], off: usize| -> f32 {
                f32::from_le_bytes(buf[off..off + 4].try_into().unwrap())
            };
            let active_morphs = read_u32(ubo, 0);
            let skin_enabled = read_u32(ubo, 4);
            let tex_mask = read_u32(ubo, 8);
            let tex_shift = read_u32(ubo, 12);
            let fetch_morph = |texel_idx: u32| -> [f32; 3] {
                let x = texel_idx & tex_mask;
                let y = texel_idx >> tex_shift;
                let linear = (y as usize) * (deform.morph_tex_width as usize) + (x as usize);
                let off = linear * 16;
                [
                    read_f32(&deform.morph_tex_rgba32f_bytes, off),
                    read_f32(&deform.morph_tex_rgba32f_bytes, off + 4),
                    read_f32(&deform.morph_tex_rgba32f_bytes, off + 8),
                ]
            };
            let joint_row = |j: u32, r: usize| -> [f32; 4] {
                let off = 1040 + (j as usize) * 48 + r * 16;
                [
                    read_f32(ubo, off),
                    read_f32(ubo, off + 4),
                    read_f32(ubo, off + 8),
                    read_f32(ubo, off + 12),
                ]
            };
            let vcount = deform.vertex_count as usize;
            let src_vb = deform.undeformed_vertex_bytes.as_deref().unwrap_or(base_vb);
            let mut out = Vec::with_capacity(vcount);
            for vi in 0..vcount {
                let voff = vi * PbrVertex::STRIDE_BYTES;
                let mut pos = [
                    read_f32(src_vb, voff),
                    read_f32(src_vb, voff + 4),
                    read_f32(src_vb, voff + 8),
                ];
                let base_n = [
                    read_f32(src_vb, voff + 12),
                    read_f32(src_vb, voff + 16),
                    read_f32(src_vb, voff + 20),
                ];
                let mut norm = base_n;
                let mut norm_modified = false;
                for m_idx in 0..active_morphs as usize {
                    let moff = 16 + m_idx * 16;
                    let w = read_f32(ubo, moff);
                    let pos_base = read_f32(ubo, moff + 4);
                    let norm_base = read_f32(ubo, moff + 8);
                    if pos_base >= 0.0 {
                        let dp = fetch_morph((pos_base as u32) + (vi as u32));
                        for c in 0..3 {
                            pos[c] += dp[c] * w;
                        }
                    }
                    if norm_base >= 0.0 {
                        let dn = fetch_morph((norm_base as u32) + (vi as u32));
                        for c in 0..3 {
                            norm[c] += dn[c] * w;
                        }
                        norm_modified = true;
                    }
                }
                if norm_modified {
                    norm = normalize3(norm).unwrap_or(base_n);
                }
                if skin_enabled != 0 {
                    let sb = deform.skin_vertex_bytes.as_deref().unwrap();
                    let soff = vi * GPU_SKIN_VERTEX_STRIDE;
                    let j = [
                        u32::from(u16::from_le_bytes(sb[soff..soff + 2].try_into().unwrap())),
                        u32::from(u16::from_le_bytes(sb[soff + 2..soff + 4].try_into().unwrap())),
                        u32::from(u16::from_le_bytes(sb[soff + 4..soff + 6].try_into().unwrap())),
                        u32::from(u16::from_le_bytes(sb[soff + 6..soff + 8].try_into().unwrap())),
                    ];
                    let w = [
                        read_f32(sb, soff + 8),
                        read_f32(sb, soff + 12),
                        read_f32(sb, soff + 16),
                        read_f32(sb, soff + 20),
                    ];
                    let w_sum = w[0].abs() + w[1].abs() + w[2].abs() + w[3].abs();
                    if w_sum > 0.0 {
                        let mut r = [[0.0f32; 4]; 3];
                        for row in 0..3 {
                            for k in 0..4 {
                                let jr = joint_row(j[k], row);
                                for c in 0..4 {
                                    r[row][c] += jr[c] * w[k];
                                }
                            }
                        }
                        let p4 = [pos[0], pos[1], pos[2], 1.0];
                        pos = [
                            r[0][0] * p4[0] + r[0][1] * p4[1] + r[0][2] * p4[2] + r[0][3] * p4[3],
                            r[1][0] * p4[0] + r[1][1] * p4[1] + r[1][2] * p4[2] + r[1][3] * p4[3],
                            r[2][0] * p4[0] + r[2][1] * p4[1] + r[2][2] * p4[2] + r[2][3] * p4[3],
                        ];
                        let c0 = [r[0][0], r[1][0], r[2][0]];
                        let c1 = [r[0][1], r[1][1], r[2][1]];
                        let c2 = [r[0][2], r[1][2], r[2][2]];
                        let n0 = cross3(c1, c2);
                        let n1 = cross3(c2, c0);
                        let n2 = cross3(c0, c1);
                        let det = c0[0] * n0[0] + c0[1] * n0[1] + c0[2] * n0[2];
                        let sign = if det < 0.0 { -1.0 } else { 1.0 };
                        let sn = [
                            (n0[0] * norm[0] + n1[0] * norm[1] + n2[0] * norm[2]) * sign,
                            (n0[1] * norm[0] + n1[1] * norm[1] + n2[1] * norm[2]) * sign,
                            (n0[2] * norm[0] + n1[2] * norm[1] + n2[2] * norm[2]) * sign,
                        ];
                        norm = normalize3(sn).unwrap_or([0.0, 1.0, 0.0]);
                    }
                }
                out.push((pos, norm));
            }
            out
        };

        let positions: Arc<[[f32; 3]]> = Arc::from(vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.2, -0.3],
            [-0.4, 1.1, 0.5],
            [0.3, -0.7, 0.9],
            [0.8, 0.6, -0.2],
            [-0.9, -0.3, 0.4],
        ]);
        let normals: Arc<[[f32; 3]]> = Arc::from(vec![
            [0.0, 0.0, 1.0],
            [0.6, 0.8, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 0.6, 0.8],
            [-0.8, 0.0, 0.6],
        ]);
        let indices: Arc<[u32]> = Arc::from(vec![0, 1, 2, 3, 4, 5]);

        // 7 morph targets (matching thermal-hand-3d): mix of pos+norm, pos-only, norm-only.
        let mut morph_targets = Vec::new();
        for t in 0..7usize {
            let s = (t as f32 + 1.0) * 0.05;
            let dp: Option<Arc<[[f32; 3]]>> = if t != 5 {
                Some(Arc::from(
                    (0..6)
                        .map(|vi| [s * (vi as f32 + 1.0), -s * 0.5, s * 0.25 * (t as f32)])
                        .collect::<Vec<_>>(),
                ))
            } else {
                None
            };
            let dn: Option<Arc<[[f32; 3]]>> = if t != 4 {
                Some(Arc::from(
                    (0..6)
                        .map(|vi| [0.05 * (t as f32), 0.03 * (vi as f32), -0.04])
                        .collect::<Vec<_>>(),
                ))
            } else {
                None
            };
            morph_targets.push(MorphTarget {
                positions: dp,
                normals: dn,
                tangents: None,
            });
        }

        // Case A: Morph-only with zero rest weights -> zero duplicate VB allocation!
        let morph_prim = Primitive {
            index_in_file: 0,
            positions: Arc::clone(&positions),
            normals: Some(Arc::clone(&normals)),
            tangents: None,
            tex_coords: Vec::new(),
            colors: None,
            influences: Vec::new(),
            indices: Arc::clone(&indices),
            material: None,
            bounds: crate::Bounds::EMPTY,
            morph_targets: morph_targets.clone(),
        };
        let morph_model = Model {
            meshes: vec![Mesh {
                name: Some("hand".to_owned()),
                primitives: vec![morph_prim.clone()],
                weights: vec![0.0; 7],
                morph_target_count: 7,
                morph_target_names: Vec::new(),
            }],
            materials: Vec::new(),
            textures: Vec::new(),
            images: Vec::new(),
            nodes: vec![id_node(Some("hand_node"), Some(0), None)],
            scene: vec![0],
            skins: Vec::new(),
            animations: Vec::new(),
            draws: vec![Draw {
                node: 0,
                mesh: 0,
                primitive: 0,
                material: None,
                skin: None,
                world: math::IDENTITY,
                mirrored: false,
            }],
            bounds: crate::Bounds::EMPTY,
            skipped: Vec::new(),
            order: vec![0],
        };
        let baked_morph = try_bake_model(&morph_model).expect("bake morph-only");
        let bm_morph = &baked_morph.meshes[0];
        assert!(!bm_morph.rest_has_nonzero_morph);
        let gd_morph =
            build_gpu_primitive_deform_data(&morph_model, bm_morph).expect("morph GPU eligible");
        assert!(
            gd_morph.undeformed_vertex_bytes.is_none(),
            "zero-rest-weight morph-only primitive must reuse static BakedMesh VB"
        );
        assert!(gd_morph.skin_vertex_bytes.is_none());
        assert!(gd_morph.morph_tex_width.is_power_of_two() && gd_morph.morph_tex_width >= 16);
        let morph_weights = [0.75, 0.0, -0.4, f32::NAN, 1.2, 0.5, f32::INFINITY];
        let ubo_morph =
            pack_gpu_deform_ubo(&gd_morph, &morph_weights, None).expect("pack morph UBO");
        let gpu_morph_verts = eval_wgsl_deformed(&gd_morph, &bm_morph.vertex_bytes(), &ubo_morph);
        let (cpu_morph_verts, _, _) = bake_primitive_deformed(
            &morph_prim,
            Some(&morph_weights),
            None,
            MAX_BAKED_VERTICES,
            MAX_BAKED_INDICES,
        )
        .expect("CPU morph bake");
        for (vi, ((gp, gn), cv)) in gpu_morph_verts
            .iter()
            .zip(cpu_morph_verts.iter())
            .enumerate()
        {
            for c in 0..3 {
                assert!(
                    (gp[c] - cv.position[c]).abs() < 1e-5,
                    "morph-only v{vi} pos[{c}] mismatch: gpu={} cpu={}",
                    gp[c],
                    cv.position[c]
                );
                assert!(
                    (gn[c] - cv.normal[c]).abs() < 1e-5,
                    "morph-only v{vi} norm[{c}] mismatch: gpu={} cpu={}",
                    gn[c],
                    cv.normal[c]
                );
            }
        }

        // Case B + C: Combined 4-bone skinning (unnormalized weights, zero-weight fallback,
        // out-of-bounds joint fallback, non-uniform & mirrored negative-det bone scale) +
        // 7 morph targets + non-zero rest morph weights.
        let skin_prim = Primitive {
            influences: vec![Influences {
                joints: Arc::from(vec![
                    [0, 1, 2, 3],
                    [1, 2, 0, 0],
                    [2, 99, 0, 0], // joint 99 out-of-bounds -> ignored
                    [3, 0, 0, 0],  // zero weights -> falls back to joint 3
                    [99, 98, 0, 0], // all joints out-of-bounds -> identity
                    [0, 3, 1, 2],  // mirrored + scaled bones
                ]),
                weights: Arc::from(vec![
                    [2.0, 1.0, 0.5, 0.5], // unnormalized sum = 4.0
                    [0.3, 0.7, 0.0, 0.0],
                    [0.6, 0.4, 0.0, 0.0],
                    [0.0, 0.0, 0.0, 0.0],
                    [0.5, 0.5, 0.0, 0.0],
                    [0.25, 0.75, 0.0, 0.0],
                ]),
            }],
            ..morph_prim.clone()
        };
        let skin_model = Model {
            meshes: vec![Mesh {
                name: Some("skinned".to_owned()),
                primitives: vec![skin_prim.clone()],
                weights: vec![0.25, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
                morph_target_count: 7,
                morph_target_names: Vec::new(),
            }],
            materials: Vec::new(),
            textures: Vec::new(),
            images: Vec::new(),
            nodes: vec![
                id_node(Some("mesh"), Some(0), Some(0)),
                id_node(Some("j0"), None, None),
                id_node(Some("j1"), None, None),
                id_node(Some("j2"), None, None),
                id_node(Some("j3"), None, None),
            ],
            scene: vec![0],
            skins: vec![Skin {
                name: None,
                joints: vec![1, 2, 3, 4],
                inverse_bind_matrices: vec![math::IDENTITY; 4],
                skeleton: None,
            }],
            animations: Vec::new(),
            draws: vec![Draw {
                node: 0,
                mesh: 0,
                primitive: 0,
                material: None,
                skin: Some(0),
                world: math::IDENTITY,
                mirrored: false,
            }],
            bounds: crate::Bounds::EMPTY,
            skipped: Vec::new(),
            order: vec![0, 1, 2, 3, 4],
        };
        let baked_skin = try_bake_model(&skin_model).expect("bake skinned+morphed");
        let bm_skin = &baked_skin.meshes[0];
        assert!(bm_skin.rest_has_nonzero_morph);
        let gd_skin =
            build_gpu_primitive_deform_data(&skin_model, bm_skin).expect("skin+morph GPU eligible");
        assert!(gd_skin.undeformed_vertex_bytes.is_some());
        assert!(gd_skin.skin_vertex_bytes.is_some());

        // Joint matrices: translation + rotation + non-uniform scale + negative-det mirror!
        let (s, c) = 0.6f32.sin_cos();
        let skin_mats: [Matrix; 4] = [
            [
                c, s, 0.0, 0.0, -s, c, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, -0.5, 0.25, 1.0,
            ],
            [
                2.0, 0.0, 0.0, 0.0, 0.0, 0.5, 0.0, 0.0, 0.0, 0.0, 1.5, 0.0, -0.3, 0.8, 0.4, 1.0,
            ],
            [
                1.0, 0.0, 0.0, 0.0, 0.0, c, s, 0.0, 0.0, -s, c, 0.0, 0.2, 0.1, -0.7, 1.0,
            ],
            // Negative determinant (mirrored bone) to test cofactor sign parity!
            [
                -1.2, 0.0, 0.0, 0.0, 0.0, 0.9, 0.0, 0.0, 0.0, 0.0, 1.1, 0.0, 0.5, 0.3, -0.2, 1.0,
            ],
        ];
        let ubo_skin = pack_gpu_deform_ubo(&gd_skin, &morph_weights, Some(&skin_mats))
            .expect("pack combined UBO");
        let gpu_skin_verts = eval_wgsl_deformed(&gd_skin, &bm_skin.vertex_bytes(), &ubo_skin);
        let (cpu_skin_verts, _, _) = bake_primitive_deformed(
            &skin_prim,
            Some(&morph_weights),
            Some(&skin_mats),
            MAX_BAKED_VERTICES,
            MAX_BAKED_INDICES,
        )
        .expect("CPU combined bake");
        for (vi, ((gp, gn), cv)) in gpu_skin_verts
            .iter()
            .zip(cpu_skin_verts.iter())
            .enumerate()
        {
            for c in 0..3 {
                assert!(
                    (gp[c] - cv.position[c]).abs() < 1e-5,
                    "combined v{vi} pos[{c}] mismatch: gpu={} cpu={}",
                    gp[c],
                    cv.position[c]
                );
                assert!(
                    (gn[c] - cv.normal[c]).abs() < 1e-5,
                    "combined v{vi} norm[{c}] mismatch: gpu={} cpu={}",
                    gn[c],
                    cv.normal[c]
                );
            }
        }

        // Verify `compute_prim_joint_bounds` tightly bounds every skinned vertex (no morphs).
        let jb = compute_prim_joint_bounds(&skin_prim, 4);
        let (cpu_skin_only, _, _) = bake_primitive_deformed(
            &skin_prim,
            None,
            Some(&skin_mats),
            MAX_BAKED_VERTICES,
            MAX_BAKED_INDICES,
        )
        .expect("CPU skin-only bake");
        let mut bmin = [f32::INFINITY; 3];
        let mut bmax = [f32::NEG_INFINITY; 3];
        for &(ji, jmin, jmax) in &jb.joints {
            let (tmin, tmax) = crate::spatial::transform_aabb(jmin, jmax, &skin_mats[ji as usize]);
            for c in 0..3 {
                bmin[c] = bmin[c].min(tmin[c]);
                bmax[c] = bmax[c].max(tmax[c]);
            }
        }
        if let Some((umin, umax)) = jb.unskinned {
            for c in 0..3 {
                bmin[c] = bmin[c].min(umin[c]);
                bmax[c] = bmax[c].max(umax[c]);
            }
        }
        for (vi, cv) in cpu_skin_only.iter().enumerate() {
            for c in 0..3 {
                assert!(
                    cv.position[c] >= bmin[c] - 1e-5 && cv.position[c] <= bmax[c] + 1e-5,
                    "joint bounds missed skinned v{vi}[{c}]={} outside [{}, {}]",
                    cv.position[c],
                    bmin[c],
                    bmax[c]
                );
            }
        }
    }

    #[test]
    fn gpu_deform_eligibility_rejects_over_limit_and_non_affine_for_cpu_fallback() {
        use crate::model::{
            Draw, Influences, Mesh, Model, MorphTarget, Node, Primitive, Skin, Transform,
        };
        use std::sync::Arc;

        let base_prim = Primitive {
            index_in_file: 0,
            positions: Arc::from(vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]),
            normals: Some(Arc::from(vec![[0.0, 0.0, 1.0]; 3])),
            tangents: None,
            tex_coords: Vec::new(),
            colors: None,
            influences: Vec::new(),
            indices: Arc::from(vec![0, 1, 2]),
            material: None,
            bounds: crate::Bounds::EMPTY,
            morph_targets: Vec::new(),
        };
        let make_model = |prim: Primitive, skin: Option<Skin>| -> Model {
            let has_skin = skin.is_some();
            Model {
                meshes: vec![Mesh {
                    name: None,
                    primitives: vec![prim],
                    weights: Vec::new(),
                    morph_target_count: 0,
                    morph_target_names: Vec::new(),
                }],
                materials: Vec::new(),
                textures: Vec::new(),
                images: Vec::new(),
                nodes: vec![Node {
                    name: None,
                    parent: None,
                    children: Vec::new(),
                    transform: Transform::Matrix(math::IDENTITY),
                    mesh: Some(0),
                    skin: has_skin.then_some(0),
                    weights: None,
                }],
                scene: vec![0],
                skins: skin.into_iter().collect(),
                animations: Vec::new(),
                draws: vec![Draw {
                    node: 0,
                    mesh: 0,
                    primitive: 0,
                    material: None,
                    skin: has_skin.then_some(0),
                    world: math::IDENTITY,
                    mirrored: false,
                }],
                bounds: crate::Bounds::EMPTY,
                skipped: Vec::new(),
                order: vec![0],
            }
        };

        // 1. Static primitive -> None
        let static_m = make_model(base_prim.clone(), None);
        let static_b = try_bake_model(&static_m).unwrap();
        assert!(build_gpu_primitive_deform_data(&static_m, &static_b.meshes[0]).is_none());

        // 2. Un-normalled morph primitive -> None (requires triangle neighbor flat normals)
        let mut no_norm = base_prim.clone();
        no_norm.normals = None;
        no_norm.morph_targets.push(MorphTarget {
            positions: Some(Arc::from(vec![[0.1, 0.0, 0.0]; 3])),
            normals: None,
            tangents: None,
        });
        let no_norm_m = make_model(no_norm, None);
        let no_norm_b = try_bake_model(&no_norm_m).unwrap();
        assert!(build_gpu_primitive_deform_data(&no_norm_m, &no_norm_b.meshes[0]).is_none());

        // 3. > 4 influences per vertex (2 influence sets) -> None
        let inf = Influences {
            joints: Arc::from(vec![[0, 0, 0, 0]; 3]),
            weights: Arc::from(vec![[1.0, 0.0, 0.0, 0.0]; 3]),
        };
        let mut two_inf = base_prim.clone();
        two_inf.influences = vec![inf.clone(), inf.clone()];
        let two_inf_m = make_model(
            two_inf,
            Some(Skin {
                name: None,
                joints: vec![0],
                inverse_bind_matrices: vec![math::IDENTITY],
                skeleton: None,
            }),
        );
        let two_inf_b = try_bake_model(&two_inf_m).unwrap();
        assert!(build_gpu_primitive_deform_data(&two_inf_m, &two_inf_b.meshes[0]).is_none());

        // 4. > MAX_GPU_SKIN_JOINTS (129 joints) -> None
        let mut over_joints = base_prim.clone();
        over_joints.influences = vec![inf.clone()];
        let over_joints_m = make_model(
            over_joints,
            Some(Skin {
                name: None,
                joints: vec![0; MAX_GPU_SKIN_JOINTS + 1],
                inverse_bind_matrices: vec![math::IDENTITY; MAX_GPU_SKIN_JOINTS + 1],
                skeleton: None,
            }),
        );
        let over_joints_b = try_bake_model(&over_joints_m).unwrap();
        assert!(build_gpu_primitive_deform_data(&over_joints_m, &over_joints_b.meshes[0]).is_none());

        // 5. > MAX_GPU_MORPH_TARGETS (65 targets) -> None
        let mut over_morphs = base_prim.clone();
        over_morphs.morph_targets = vec![
            MorphTarget {
                positions: Some(Arc::from(vec![[0.01, 0.0, 0.0]; 3])),
                normals: None,
                tangents: None,
            };
            MAX_GPU_MORPH_TARGETS + 1
        ];
        let over_morphs_m = make_model(over_morphs, None);
        let over_morphs_b = try_bake_model(&over_morphs_m).unwrap();
        assert!(build_gpu_primitive_deform_data(&over_morphs_m, &over_morphs_b.meshes[0]).is_none());

        // 6. Over MAX_GPU_MORPH_TEXELS (100,000 verts x 22 position targets = 2,200,000 > 2,097,152)
        //    must be rejected consistently by BOTH `estimate_gpu_primitive_deform_bytes` and
        //    `build_gpu_primitive_deform_data`.
        let mut over_texels = Primitive {
            index_in_file: 0,
            positions: Arc::from(vec![[0.0, 0.0, 0.0]; 100_000]),
            normals: Some(Arc::from(vec![[0.0, 0.0, 1.0]; 100_000])),
            tangents: None,
            tex_coords: Vec::new(),
            colors: None,
            influences: Vec::new(),
            indices: Arc::from(vec![0, 1, 2]),
            material: None,
            bounds: crate::Bounds::EMPTY,
            morph_targets: Vec::new(),
        };
        over_texels.morph_targets = vec![
            MorphTarget {
                positions: Some(Arc::from(vec![[0.01, 0.0, 0.0]; 100_000])),
                normals: None,
                tangents: None,
            };
            22
        ];
        let over_texels_m = make_model(over_texels, None);
        let over_texels_b = try_bake_model(&over_texels_m).unwrap();
        assert!(estimate_gpu_primitive_deform_bytes(&over_texels_m, &over_texels_b.meshes[0]).is_none());
        assert!(build_gpu_primitive_deform_data(&over_texels_m, &over_texels_b.meshes[0]).is_none());

        // 7. Tiny uniform scale (0.0001) on a skinned joint must preserve +Z normal in CPU
        //    `transform_normal_cofactor` matching GPU `transform_normal` (no premature +Y fallback).
        let mut tiny_skin = base_prim.clone();
        tiny_skin.influences = vec![inf.clone()];
        let tiny_mat = [
            1e-4, 0.0, 0.0, 0.0,
            0.0, 1e-4, 0.0, 0.0,
            0.0, 0.0, 1e-4, 0.0,
            0.0, 0.0, 0.0, 1.0,
        ];
        let (tiny_verts, _, _) = bake_primitive_deformed(
            &tiny_skin,
            None,
            Some(&[tiny_mat]),
            MAX_BAKED_VERTICES,
            MAX_BAKED_INDICES,
        )
        .expect("tiny uniform scale skin bake");
        for v in &tiny_verts {
            assert!(
                (v.normal[2] - 1.0).abs() < 1e-5 && v.normal[1].abs() < 1e-5,
                "0.0001 uniform joint scale must preserve +Z normal matching WGSL transform_normal, got {:?}",
                v.normal
            );
        }

        // 8. `compute_prim_joint_bounds` linear centroid matches 99% z=2 + 1% z=102 -> z=3.0
        //    (NOT conservative AABB midpoint z=52.0), while conservative bounds span [2.0, 102.0].
        let mut weighted_skin = base_prim.clone();
        weighted_skin.positions = Arc::from(vec![[0.0, 0.0, 0.0]; 3]);
        weighted_skin.influences = vec![Influences {
            joints: Arc::from(vec![[0, 1, 0, 0]; 3]),
            weights: Arc::from(vec![[0.99, 0.01, 0.0, 0.0]; 3]),
        }];
        let jb_weighted = compute_prim_joint_bounds(&weighted_skin, 2);
        let m_near = [
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 2.0, 1.0,
        ];
        let m_far = [
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 102.0, 1.0,
        ];
        let mats_pair = [m_near, m_far];
        let mut csum = [0.0f32; 3];
        for &(ji, wpos, wsum) in &jb_weighted.centroid_joints {
            let m = &mats_pair[ji as usize];
            csum[0] += m[0] * wpos[0] + m[4] * wpos[1] + m[8] * wpos[2] + m[12] * wsum;
            csum[1] += m[1] * wpos[0] + m[5] * wpos[1] + m[9] * wpos[2] + m[13] * wsum;
            csum[2] += m[2] * wpos[0] + m[6] * wpos[1] + m[10] * wpos[2] + m[14] * wsum;
        }
        let inv_n = 1.0 / (jb_weighted.centroid_vertex_count as f32);
        let centroid_z = csum[2] * inv_n;
        assert!(
            (centroid_z - 3.0).abs() < 1e-4,
            "weighted linear centroid must be z=3.0 (not conservative midpoint 52.0), got {centroid_z}"
        );

        // 9. Exact estimate parity + non-affine / non-finite joint matrices rejected by `pack_gpu_deform_ubo`
        let mut valid_skin = base_prim;
        valid_skin.influences = vec![inf];
        let valid_m = make_model(
            valid_skin,
            Some(Skin {
                name: None,
                joints: vec![0],
                inverse_bind_matrices: vec![math::IDENTITY],
                skeleton: None,
            }),
        );
        let valid_b = try_bake_model(&valid_m).unwrap();
        let est = estimate_gpu_primitive_deform_bytes(&valid_m, &valid_b.meshes[0])
            .expect("valid skin estimate");
        let gd = build_gpu_primitive_deform_data(&valid_m, &valid_b.meshes[0])
            .expect("valid skin eligible");
        assert_eq!(
            est.undeformed_vb_bytes,
            gd.undeformed_vertex_bytes.as_ref().map_or(0, |b| b.len() as u64)
        );
        assert_eq!(
            est.skin_vb_bytes,
            gd.skin_vertex_bytes.as_ref().map_or(0, |b| b.len() as u64)
        );
        assert_eq!(est.morph_tex_bytes, gd.morph_tex_rgba32f_bytes.len() as u64);
        assert!(pack_gpu_deform_ubo(&gd, &[], Some(&[math::IDENTITY])).is_some());
        let mut projective = math::IDENTITY;
        projective[3] = 0.25;
        assert!(pack_gpu_deform_ubo(&gd, &[], Some(&[projective])).is_none());
        let mut nan_mat = math::IDENTITY;
        nan_mat[12] = f32::NAN;
        assert!(pack_gpu_deform_ubo(&gd, &[], Some(&[nan_mat])).is_none());
        let too_many = vec![math::IDENTITY; MAX_GPU_SKIN_JOINTS + 1];
        assert!(pack_gpu_deform_ubo(&gd, &[], Some(&too_many)).is_none());

        // 10. `estimate_prim_joint_bounds_max_heap_bytes` conservatively bounds
        //     `compute_prim_joint_bounds(...).heap_bytes()` across empty, unskinned,
        //     dense-skinned, and skinned+morphed primitives.
        assert_eq!(
            estimate_prim_joint_bounds_max_heap_bytes(&weighted_skin, 0),
            0
        );
        assert_eq!(
            estimate_prim_joint_bounds_max_heap_bytes(&weighted_skin, 2),
            jb_weighted.heap_bytes(),
            "dense all-joints-touched skin-only estimate must match exact heap_bytes()"
        );
        let mut morphed_skin = weighted_skin.clone();
        morphed_skin.morph_targets = vec![
            MorphTarget {
                positions: Some(Arc::from(vec![[0.1, 0.2, 0.3]; 3])),
                normals: None,
                tangents: None,
            },
            MorphTarget {
                positions: None,
                normals: Some(Arc::from(vec![[0.0, 1.0, 0.0]; 3])),
                tangents: None,
            },
        ];
        let jb_morphed = compute_prim_joint_bounds(&morphed_skin, 2);
        let est_morphed = estimate_prim_joint_bounds_max_heap_bytes(&morphed_skin, 2);
        assert!(
            est_morphed >= jb_morphed.heap_bytes(),
            "conservative estimate ({est_morphed}) must be >= actual heap_bytes() ({})",
            jb_morphed.heap_bytes()
        );
        assert_eq!(
            est_morphed,
            jb_morphed.heap_bytes(),
            "all joints active on position morph target must match exact heap_bytes()"
        );
        let mut unskinned_morphed = morphed_skin;
        unskinned_morphed.influences.clear();
        let jb_unskinned = compute_prim_joint_bounds(&unskinned_morphed, 4);
        assert_eq!(
            estimate_prim_joint_bounds_max_heap_bytes(&unskinned_morphed, 4),
            jb_unskinned.heap_bytes(),
            "unskinned primitive with morph targets must match exact heap_bytes()"
        );
    }
}
