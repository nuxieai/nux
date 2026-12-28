//! Flat DOD table (`Model3dTable`) for native `<model3d>` drawables (`63014`)
//! backed by `nux-model3d` (pure-Rust GLB parser, pose evaluator, and orbit physics).
//!
//! Zero idle cost when static (`autoRotateSpeed == 0`, no active orbit inertia,
//! and no playing `animationClip`).

#[cfg(test)]
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::Arc;

use nux_kernels::math::mat2d::Mat2D;
pub use nux_model3d::bake::DecodedTextureImage;
use nux_model3d::bake::{
    BakedScene, MAX_BAKED_INDICES, MAX_BAKED_VERTICES, MODEL3D_UBO_BYTE_SIZE,
    bake_primitive_deformed, contact_shadow_quad, contact_shadow_texture_rgba,
    orbit_camera_matrices, pack_contact_shadow_ubo, pack_draw_globals_ubo, skin_matrices,
    try_bake_model, try_bake_model_with_images, view_space_depth,
};
use nux_model3d::{
    AnimationPath, Filter as GlFilter, Model, Wrap as GlWrap, math as model_math, pbr_shader_rstb,
    pose,
};
use nux_render_api::{
    BlendMode, Factory, ImageSampler, Mat2D as RenderMat2D, Model3dAddressMode, Model3dFilterMode,
    Model3dGpuCache, Model3dImageData, Model3dMeshPrimitiveData, Model3dPassDraw,
    Model3dPassParams, Model3dSamplerSpec, Model3dSurfaceState, Model3dTextureData, Renderer,
    SharedModel3dAssetCache,
};

use crate::compact_map::{
    CompactFastU64U32Map, CompactKeyHashMap, CompactStringU32Map, CompactU64HashMap,
    CompactU64HashSet,
};
use crate::id::{Model3dId, NodeIdx};
use crate::nxcb::BorrowedValue;
use crate::tree::TreeTable;

pub const TYPE_MODEL3D_ASSET: u16 = 63013;
pub const TYPE_MODEL3D: u16 = 63014;

pub const PROP_COMPONENT_NAME: u16 = 4;
pub const PROP_MODEL3D_ASSET_ID: u16 = 63060;
pub const PROP_MODEL3D_YAW: u16 = 63061;
pub const PROP_MODEL3D_PITCH: u16 = 63062;
pub const PROP_MODEL3D_DISTANCE: u16 = 63063;
pub const PROP_MODEL3D_FOV: u16 = 63064;
pub const PROP_MODEL3D_ORBIT_ENABLED: u16 = 63065;
pub const PROP_MODEL3D_AUTO_ROTATE_SPEED: u16 = 63066;
pub const PROP_MODEL3D_ENVIRONMENT_PRESET: u16 = 63067;
pub const PROP_MODEL3D_EXPOSURE: u16 = 63068;
pub const PROP_MODEL3D_TONE_MAPPING: u16 = 63069;
pub const PROP_MODEL3D_ANIMATION_CLIP: u16 = 63070;
pub const PROP_MODEL3D_ANIMATION_TIME: u16 = 63071;
pub const PROP_MODEL3D_PAUSED: u16 = 63072;
pub const PROP_MODEL3D_SHADOW: u16 = 63073;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Model3dEnvironmentPreset {
    Studio = 0,
    Warm = 1,
    Cool = 2,
    Dark = 3,
    Sunset = 4,
    Neon = 5,
}

impl Model3dEnvironmentPreset {
    pub fn from_u32(v: u32) -> Self {
        match v {
            1 => Self::Warm,
            2 => Self::Cool,
            3 => Self::Dark,
            4 => Self::Sunset,
            5 => Self::Neon,
            _ => Self::Studio,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Model3dToneMapping {
    AgX = 0,
    Aces = 1,
    Linear = 2,
}

impl Model3dToneMapping {
    pub fn from_u32(v: u32) -> Self {
        match v {
            1 => Self::Aces,
            2 => Self::Linear,
            _ => Self::AgX,
        }
    }
}

#[cfg(test)]
thread_local! {
    static GLB_BAKE_COUNT: Cell<usize> = const { Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn reset_glb_bake_count() {
    GLB_BAKE_COUNT.with(|c| c.set(0));
}

#[cfg(test)]
pub(crate) fn glb_bake_count() -> usize {
    GLB_BAKE_COUNT.with(Cell::get)
}

/// Per-model cap on CPU RAM retained for immutable GPU deformation buffers
/// (shared morph-delta textures, undeformed bind-pose vertex streams, and skin
/// streams). Primitives that would exceed this cap fall back seamlessly to the
/// dynamic CPU deformation path.
pub const MAX_MODEL_GPU_DEFORM_CPU_BYTES: usize = 32 * 1024 * 1024;
/// Aggregate cap on CPU RAM retained for immutable GPU deformation buffers
/// across all models registered in one `Scene3dAssetRegistry`.
pub const MAX_REGISTRY_GPU_DEFORM_CPU_BYTES: usize = 64 * 1024 * 1024;

#[derive(Default)]
struct ModelGpuDeformCacheInner {
    morph_textures: HashMap<
        (usize, usize),
        (
            u32,
            u32,
            Arc<[u8]>,
            Vec<nux_model3d::bake::GpuMorphTargetLayout>,
        ),
    >,
    undeformed_vbs: HashMap<(usize, usize), Arc<[u8]>>,
    skin_vbs: HashMap<(usize, usize, usize), Arc<[u8]>>,
    joint_bounds: HashMap<(usize, usize, usize), Arc<nux_model3d::bake::PrimJointBounds>>,
    allocated_bytes: usize,
}

/// Per-pass deduplication tracker for immutable CPU GPU-deformation buffers
/// and per-joint metadata projected during `<scene3d>` MSAA budget preflight.
///
/// Keys use the underlying [`ModelGpuDeformCache`] identity (`cache_ptr`) rather
/// than `asset_id` so two asset IDs registered from the same shared
/// `Arc<BakedModel3d>` share both deduplication and the 32 MiB per-cache cap.
#[derive(Default)]
pub struct ModelGpuDeformCpuProjection {
    morph: std::collections::HashSet<(usize, usize, usize)>,
    undef: std::collections::HashSet<(usize, usize, usize)>,
    skin: std::collections::HashSet<(usize, usize, usize, usize)>,
    joint_bounds: std::collections::HashSet<(usize, usize, usize, usize)>,
}

/// Asset-scoped shared, byte-bounded cache of immutable GPU deformation
/// sub-buffers (`morph_textures`, `undeformed_vbs`, `skin_vbs`, `joint_bounds`).
///
/// Multiple `BakedMesh` variants of the same `(mesh, primitive)` (for example,
/// multiple nodes referencing the same morphable mesh with different rest
/// weights) share ONE `Arc<[u8]>` copy of the morph-delta texture and undeformed
/// bind-pose stream instead of duplicating memory per variant.
#[derive(Default)]
pub struct ModelGpuDeformCache {
    inner: std::sync::Mutex<ModelGpuDeformCacheInner>,
    allocated_bytes: std::sync::atomic::AtomicUsize,
}

impl ModelGpuDeformCache {
    #[inline]
    fn cache_identity(&self) -> usize {
        self as *const Self as usize
    }

    /// Returns the total unique CPU bytes currently allocated inside this model's
    /// GPU deformation cache (lock-free).
    pub fn allocated_bytes(&self) -> usize {
        self.allocated_bytes
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Computes conservative upper-bound additional unique CPU bytes that would
    /// be allocated for `bm` (including immutable morph/undeformed/skin buffers
    /// AND per-joint bounds/centroid metadata charged by [`Self::get_or_build`];
    /// 0 if all sub-buffers and metadata are already shared in this cache or
    /// projected by an earlier primitive in the same MSAA preflight pass), or
    /// `None` if `bm` is ineligible for GPU deformation.
    pub fn estimate_additional_cpu_bytes_dedup(
        &self,
        model: &Model,
        bm: &nux_model3d::bake::BakedMesh,
        proj: &ModelGpuDeformCpuProjection,
    ) -> Option<usize> {
        let est = nux_model3d::bake::estimate_gpu_primitive_deform_bytes(model, bm)?;
        let Ok(inner) = self.inner.lock() else {
            return None;
        };
        let cache_id = self.cache_identity();
        let mut delta = 0usize;
        let mp_key = (bm.mesh, bm.primitive);
        if est.morph_tex_bytes > 0
            && !inner.morph_textures.contains_key(&mp_key)
            && !proj.morph.contains(&(cache_id, bm.mesh, bm.primitive))
        {
            delta = delta.saturating_add(usize::try_from(est.morph_tex_bytes).ok()?);
        }
        if est.undeformed_vb_bytes > 0
            && !inner.undeformed_vbs.contains_key(&mp_key)
            && !proj.undef.contains(&(cache_id, bm.mesh, bm.primitive))
        {
            delta = delta.saturating_add(usize::try_from(est.undeformed_vb_bytes).ok()?);
        }
        if est.skin_vb_bytes > 0
            && let Some(si) = bm.skin
            && !inner.skin_vbs.contains_key(&(bm.mesh, bm.primitive, si))
            && !proj.skin.contains(&(cache_id, bm.mesh, bm.primitive, si))
        {
            delta = delta.saturating_add(usize::try_from(est.skin_vb_bytes).ok()?);
        }
        if let Some(si) = bm.skin
            && !inner.joint_bounds.contains_key(&(bm.mesh, bm.primitive, si))
            && !proj
                .joint_bounds
                .contains(&(cache_id, bm.mesh, bm.primitive, si))
        {
            let prim = model
                .meshes
                .get(bm.mesh)
                .and_then(|m| m.primitives.get(bm.primitive))?;
            let skin = model.skins.get(si)?;
            let joint_count = skin.joints.len().min(skin.inverse_bind_matrices.len());
            let jb_bytes =
                nux_model3d::bake::estimate_prim_joint_bounds_max_heap_bytes(prim, joint_count);
            delta = delta.saturating_add(jb_bytes);
        }
        Some(delta)
    }

    /// Marks `bm`'s unique sub-buffers and joint metadata as projected during
    /// MSAA preflight once budget admission succeeds.
    pub fn record_projected_cpu_keys(
        &self,
        bm: &nux_model3d::bake::BakedMesh,
        est: nux_model3d::bake::GpuDeformByteEstimate,
        proj: &mut ModelGpuDeformCpuProjection,
    ) {
        let cache_id = self.cache_identity();
        if est.morph_tex_bytes > 0 {
            proj.morph.insert((cache_id, bm.mesh, bm.primitive));
        }
        if est.undeformed_vb_bytes > 0 {
            proj.undef.insert((cache_id, bm.mesh, bm.primitive));
        }
        if est.skin_vb_bytes > 0
            && let Some(si) = bm.skin
        {
            proj.skin.insert((cache_id, bm.mesh, bm.primitive, si));
        }
        if let Some(si) = bm.skin {
            proj.joint_bounds
                .insert((cache_id, bm.mesh, bm.primitive, si));
        }
    }

    /// Returns (and lazily builds within per-model + registry CPU byte caps) the
    /// shared immutable GPU deformation buffers and per-joint centroid metadata
    /// for `bm`.
    pub fn get_or_build(
        &self,
        model: &Model,
        bm: &nux_model3d::bake::BakedMesh,
        max_additional_registry_bytes: usize,
    ) -> Option<Arc<nux_model3d::bake::GpuPrimitiveDeformData>> {
        let est = nux_model3d::bake::estimate_gpu_primitive_deform_bytes(model, bm)?;
        let prim = model
            .meshes
            .get(bm.mesh)
            .and_then(|m| m.primitives.get(bm.primitive))?;
        let vcount = est.vertex_count as usize;
        let mp_key = (bm.mesh, bm.primitive);
        let Ok(mut inner) = self.inner.lock() else {
            return None;
        };

        let need_morph = est.morph_tex_bytes > 0 && !inner.morph_textures.contains_key(&mp_key);
        let need_undef = est.undeformed_vb_bytes > 0 && !inner.undeformed_vbs.contains_key(&mp_key);
        let need_skin = est.skin_vb_bytes > 0
            && bm
                .skin
                .is_some_and(|si| !inner.skin_vbs.contains_key(&(bm.mesh, bm.primitive, si)));
        let need_joint_bounds = bm
            .skin
            .is_some_and(|si| !inner.joint_bounds.contains_key(&(bm.mesh, bm.primitive, si)));

        let mut additional = 0usize;
        if need_morph {
            additional = additional.saturating_add(usize::try_from(est.morph_tex_bytes).ok()?);
        }
        if need_undef {
            additional = additional.saturating_add(usize::try_from(est.undeformed_vb_bytes).ok()?);
        }
        if need_skin {
            additional = additional.saturating_add(usize::try_from(est.skin_vb_bytes).ok()?);
        }
        // Fail fast BEFORE allocating any buffer if base buffers alone exceed cap.
        if inner.allocated_bytes.saturating_add(additional) > MAX_MODEL_GPU_DEFORM_CPU_BYTES
            || additional > max_additional_registry_bytes
        {
            return None;
        }

        // Lazily compute per-joint bounds + sparse per-joint morph centroid
        // metadata FIRST (if skinned & not yet cached) and enforce its exact
        // heap size against BOTH per-model and registry CPU byte caps before
        // allocating/caching any large morph/vertex buffers.
        let built_joint_bounds = if need_joint_bounds && let Some(si) = bm.skin {
            let skin = model.skins.get(si)?;
            let joint_count = skin.joints.len().min(skin.inverse_bind_matrices.len());
            let jb = Arc::new(nux_model3d::bake::compute_prim_joint_bounds(
                prim,
                joint_count,
            ));
            let jb_bytes = jb.heap_bytes();
            additional = additional.saturating_add(jb_bytes);
            if inner.allocated_bytes.saturating_add(additional) > MAX_MODEL_GPU_DEFORM_CPU_BYTES
                || additional > max_additional_registry_bytes
            {
                return None;
            }
            Some((si, jb, jb_bytes))
        } else {
            None
        };

        let (morph_tex_width, morph_tex_height, morph_tex_rgba32f_bytes, morph_targets) =
            if est.morph_tex_bytes > 0 {
                if let Some(existing) = inner.morph_textures.get(&mp_key) {
                    existing.clone()
                } else {
                    let built = nux_model3d::bake::build_gpu_morph_texture(prim, vcount)?;
                    let bytes = built.2.len();
                    inner.morph_textures.insert(mp_key, built.clone());
                    inner.allocated_bytes = inner.allocated_bytes.saturating_add(bytes);
                    built
                }
            } else {
                let layouts = prim
                    .morph_targets
                    .iter()
                    .map(|_| nux_model3d::bake::GpuMorphTargetLayout {
                        pos_base: None,
                        norm_base: None,
                    })
                    .collect();
                (0, 0, Arc::from([]), layouts)
            };

        let undeformed_vertex_bytes = if est.undeformed_vb_bytes > 0 {
            if let Some(existing) = inner.undeformed_vbs.get(&mp_key) {
                Some(Arc::clone(existing))
            } else {
                let built = nux_model3d::bake::build_gpu_undeformed_vertex_bytes(prim, vcount)?;
                let bytes = built.len();
                inner.undeformed_vbs.insert(mp_key, Arc::clone(&built));
                inner.allocated_bytes = inner.allocated_bytes.saturating_add(bytes);
                Some(built)
            }
        } else {
            None
        };

        let skin_vertex_bytes = if est.skin_vb_bytes > 0 {
            let si = bm.skin?;
            let sk_key = (bm.mesh, bm.primitive, si);
            if let Some(existing) = inner.skin_vbs.get(&sk_key) {
                Some(Arc::clone(existing))
            } else {
                let skin = model.skins.get(si)?;
                let joint_count = skin.joints.len().min(skin.inverse_bind_matrices.len());
                let built = nux_model3d::bake::build_gpu_skin_vertex_bytes(prim, vcount, joint_count)?;
                let bytes = built.len();
                inner.skin_vbs.insert(sk_key, Arc::clone(&built));
                inner.allocated_bytes = inner.allocated_bytes.saturating_add(bytes);
                Some(built)
            }
        } else {
            None
        };

        let joint_bounds = if let Some((si, jb, jb_bytes)) = built_joint_bounds {
            inner
                .joint_bounds
                .insert((bm.mesh, bm.primitive, si), Arc::clone(&jb));
            inner.allocated_bytes = inner.allocated_bytes.saturating_add(jb_bytes);
            Some(jb)
        } else if let Some(si) = bm.skin {
            inner
                .joint_bounds
                .get(&(bm.mesh, bm.primitive, si))
                .cloned()
        } else {
            None
        };

        self.allocated_bytes
            .store(inner.allocated_bytes, std::sync::atomic::Ordering::Relaxed);

        Some(Arc::new(nux_model3d::bake::GpuPrimitiveDeformData {
            vertex_count: est.vertex_count,
            undeformed_vertex_bytes,
            skin_vertex_bytes,
            morph_tex_width,
            morph_tex_height,
            morph_tex_rgba32f_bytes,
            morph_targets,
            joint_bounds,
        }))
    }
}

/// Pre-baked vertex/index byte buffers for one primitive of a registered GLB asset.
pub struct BakedPrimitiveBytes {
    pub vertex_bytes: Vec<u8>,
    pub index_bytes: Vec<u8>,
    pub index_count: u32,
    /// Lazily prepared static immutable GPU deformation buffers (shared via
    /// `Arc<[u8]>` inside [`ModelGpuDeformCache`]). Populated only on success so
    /// transient budget rejections never permanently poison this primitive.
    gpu_deform: std::sync::OnceLock<Arc<nux_model3d::bake::GpuPrimitiveDeformData>>,
}

impl Clone for BakedPrimitiveBytes {
    fn clone(&self) -> Self {
        let cell = std::sync::OnceLock::new();
        if let Some(val) = self.gpu_deform.get() {
            let _ = cell.set(Arc::clone(val));
        }
        Self {
            vertex_bytes: self.vertex_bytes.clone(),
            index_bytes: self.index_bytes.clone(),
            index_count: self.index_count,
            gpu_deform: cell,
        }
    }
}

impl BakedPrimitiveBytes {
    /// Returns (and lazily initializes within per-model + registry CPU byte caps)
    /// the immutable GPU deformation buffers for `bm` if eligible for GPU
    /// vertex-shader skinning/morphing.
    pub fn gpu_deform_or_init_bounded(
        &self,
        model: &Model,
        bm: &nux_model3d::bake::BakedMesh,
        cache: &ModelGpuDeformCache,
        max_additional_registry_bytes: usize,
    ) -> Option<&nux_model3d::bake::GpuPrimitiveDeformData> {
        if let Some(cached) = self.gpu_deform.get() {
            return Some(cached.as_ref());
        }
        let built = cache.get_or_build(model, bm, max_additional_registry_bytes)?;
        Some(self.gpu_deform.get_or_init(|| built).as_ref())
    }

    /// Returns the already-initialized GPU deformation buffers without triggering
    /// initialization (used when building upload descriptors for static models).
    pub fn gpu_deform_cached(&self) -> Option<&nux_model3d::bake::GpuPrimitiveDeformData> {
        self.gpu_deform.get().map(Arc::as_ref)
    }
}

/// Immutable parsed and baked `.glb` model payload shared across `EngineAssetStore`
/// and every `Scene` / `Model3dTable` / `Scene3dTable` that mounts it so embedded
/// PBR PNG/JPEG/WebP textures and vertex buffers are decoded and packed once.
pub struct BakedModel3d {
    pub model: Arc<Model>,
    pub baked: Arc<BakedScene>,
    pub baked_bytes: Arc<Vec<BakedPrimitiveBytes>>,
    /// Shared, byte-bounded CPU cache of immutable GPU deformation buffers for
    /// this model's primitives.
    pub gpu_deform_cache: Arc<ModelGpuDeformCache>,
    /// Exact base static GPU byte footprint (`vertex_bytes + index_bytes +
    /// texture mipmap chains`, excluding optional GPU deformation uploads).
    pub base_gpu_bytes: u64,
    /// Pre-baked ground contact shadow quad placed beneath `baked.norm_min[1]`.
    pub shadow_prim: Arc<BakedPrimitiveBytes>,
    /// Precomputed 32x32 smooth radial-falloff straight-alpha RGBA8 shadow texture.
    pub shadow_image: Arc<DecodedTextureImage>,
    /// Center of the ground contact shadow quad in normalized space (for blend sorting).
    pub shadow_center: [f32; 3],
}

impl BakedModel3d {
    /// Parses, validates, and bakes binary glTF (`.glb`) bytes into a shared
    /// [`BakedModel3d`] once.
    pub fn from_glb(glb_bytes: &[u8]) -> Result<Arc<Self>, String> {
        #[cfg(test)]
        GLB_BAKE_COUNT.with(|c| c.set(c.get().saturating_add(1)));
        let model = Arc::new(nux_model3d::read(glb_bytes).map_err(|e| e.to_string())?);
        let baked = Arc::new(try_bake_model(&model).map_err(|e| e.to_string())?);
        Ok(Self::finish_bake(model, baked))
    }

    /// Parses binary glTF (`.glb`) bytes and bakes them using caller-supplied
    /// pre-decoded straight-alpha RGBA8 textures (indexed 1:1 with
    /// `nux_model3d::extract_encoded_images`), without invoking software image
    /// decoders.
    pub fn from_glb_with_images(
        glb_bytes: &[u8],
        images: Vec<Option<DecodedTextureImage>>,
    ) -> Result<Arc<Self>, String> {
        #[cfg(test)]
        GLB_BAKE_COUNT.with(|c| c.set(c.get().saturating_add(1)));
        let model = Arc::new(nux_model3d::read(glb_bytes).map_err(|e| e.to_string())?);
        Self::from_model_with_images(model, images)
    }

    /// Bakes an already-parsed [`Model`] using caller-supplied pre-decoded
    /// straight-alpha RGBA8 textures (indexed 1:1 with `model.images`), without
    /// invoking software image decoders.
    pub fn from_model_with_images(
        model: Arc<Model>,
        images: Vec<Option<DecodedTextureImage>>,
    ) -> Result<Arc<Self>, String> {
        let baked =
            Arc::new(try_bake_model_with_images(&model, images).map_err(|e| e.to_string())?);
        Ok(Self::finish_bake(model, baked))
    }

    fn finish_bake(model: Arc<Model>, baked: Arc<BakedScene>) -> Arc<Self> {
        let baked_bytes: Arc<Vec<BakedPrimitiveBytes>> = Arc::new(
            baked
                .meshes
                .iter()
                .map(|m| BakedPrimitiveBytes {
                    vertex_bytes: m.vertex_bytes(),
                    index_bytes: m.index_bytes(),
                    index_count: m.indices.len() as u32,
                    gpu_deform: std::sync::OnceLock::new(),
                })
                .collect(),
        );
        let (shadow_verts, shadow_idxs, shadow_center) =
            contact_shadow_quad(baked.norm_min, baked.norm_max);
        let mut shadow_vbytes =
            Vec::with_capacity(shadow_verts.len() * nux_model3d::bake::PbrVertex::STRIDE_BYTES);
        for v in &shadow_verts {
            shadow_vbytes.extend_from_slice(&v.to_le_bytes());
        }
        let mut shadow_ibytes = Vec::with_capacity(shadow_idxs.len() * 4);
        for &idx in &shadow_idxs {
            shadow_ibytes.extend_from_slice(&idx.to_le_bytes());
        }
        let shadow_prim = Arc::new(BakedPrimitiveBytes {
            vertex_bytes: shadow_vbytes,
            index_bytes: shadow_ibytes,
            index_count: shadow_idxs.len() as u32,
            gpu_deform: std::sync::OnceLock::new(),
        });
        let base_gpu_bytes = {
            let prim_views: Vec<Model3dMeshPrimitiveData<'_>> = baked_bytes
                .iter()
                .map(|b| Model3dMeshPrimitiveData {
                    vertex_bytes: &b.vertex_bytes,
                    index_bytes: &b.index_bytes,
                    index_count: b.index_count,
                    deform: None,
                })
                .collect();
            let img_views: Vec<Model3dImageData<'_>> = baked
                .images
                .iter()
                .map(|opt| match opt {
                    Some(img) => Model3dImageData {
                        width: img.width,
                        height: img.height,
                        rgba_pixels: &img.pixels,
                    },
                    None => Model3dImageData {
                        width: 0,
                        height: 0,
                        rgba_pixels: &[],
                    },
                })
                .collect();
            nux_render_api::estimate_model_asset_gpu_bytes(&prim_views, &img_views)
        };
        let shadow_image = Arc::new(contact_shadow_texture_rgba());
        Arc::new(Self {
            model,
            baked,
            baked_bytes,
            gpu_deform_cache: Arc::new(ModelGpuDeformCache::default()),
            base_gpu_bytes,
            shadow_prim,
            shadow_image,
            shadow_center,
        })
    }
}

/// Registered parsed GLB model asset shared across all referencing `Model3d` nodes.
#[derive(Clone)]
pub struct RegisteredModel3dAsset {
    pub asset_id: u32,
    pub name: String,
    pub revision: u64,
    pub model: Arc<Model>,
    pub baked: Arc<BakedScene>,
    pub baked_bytes: Arc<Vec<BakedPrimitiveBytes>>,
    /// Shared, byte-bounded CPU cache of immutable GPU deformation buffers for
    /// this model's primitives.
    pub gpu_deform_cache: Arc<ModelGpuDeformCache>,
    /// Exact base static GPU byte footprint (`vertex_bytes + index_bytes +
    /// texture mipmap chains`, excluding optional GPU deformation uploads).
    pub base_gpu_bytes: u64,
    /// Pre-baked ground contact shadow quad placed beneath `baked.norm_min[1]`.
    pub shadow_prim: Arc<BakedPrimitiveBytes>,
    /// Precomputed 32x32 smooth radial-falloff straight-alpha RGBA8 shadow texture.
    pub shadow_image: Arc<DecodedTextureImage>,
    /// Center of the ground contact shadow quad in normalized space (for blend sorting).
    pub shadow_center: [f32; 3],
}

pub struct Model3dEntry {
    pub alive: bool,
    pub node: NodeIdx,
    pub name: String,
    pub asset_id: Option<u32>,
    pub asset_name: Option<String>,
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
    pub fov: f32,
    pub orbit_enabled: bool,
    pub auto_rotate_speed: f32,
    pub environment_preset: Model3dEnvironmentPreset,
    pub exposure: f32,
    pub tone_mapping: Model3dToneMapping,
    pub animation_clip: String,
    pub animation_time: f32,
    pub paused: bool,
    pub shadow: bool,
    /// Interactive orbit velocity (deg/s) for post-drag inertia decay.
    pub orbit_vel_yaw: f32,
    pub orbit_vel_pitch: f32,
    /// Accumulated drag delta from `pointer_move` calls where `dt == 0.0`,
    /// resolved into angular velocity on the next `advance(dt)` or `pointer_up`.
    pub pending_drag_dyaw: f32,
    pub pending_drag_dpitch: f32,
    /// Elapsed idle time since the last drag sample while `dragging == true`.
    pub drag_idle_time: f32,
    /// Whether a drag move arrived before this step's `advance(dt)`.
    pub drag_moved_this_step: bool,
    pub dragging: bool,
    pub dirty: bool,
    pub draw_count: u64,
    pub last_error: Option<String>,
    pub surface: Model3dSurfaceState,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Model3dAdvanceStats {
    pub ticked: usize,
    pub needs_redraw: bool,
}

pub struct Model3dTable {
    assets: CompactU64HashMap<u32, RegisteredModel3dAsset>,
    asset_names: CompactStringU32Map<u32>,
    models: Vec<Model3dEntry>,
    free_models: Vec<Model3dId>,
    node_to_model: CompactFastU64U32Map<NodeIdx, Model3dId>,
    gpu: Model3dGpuCache,
    pixel_ratio: f32,
    /// Captured interactive orbit gesture: `(model_node, pointer_id, last_x, last_y, viewport_height)`.
    active_orbit: Option<(NodeIdx, i32, f32, f32, f32)>,
    pub(crate) flush_ore_before_draw: bool,
}

impl Default for Model3dTable {
    fn default() -> Self {
        Self::new()
    }
}

impl Model3dTable {
    pub fn new() -> Self {
        Self::new_with_shared_gpu_assets(SharedModel3dAssetCache::default())
    }

    pub fn new_with_shared_gpu_assets(shared_assets: SharedModel3dAssetCache) -> Self {
        Self {
            assets: CompactU64HashMap::new(),
            asset_names: CompactStringU32Map::new(),
            models: Vec::new(),
            free_models: Vec::new(),
            node_to_model: CompactFastU64U32Map::new(),
            gpu: Model3dGpuCache::new_with_shared_assets(shared_assets),
            pixel_ratio: 1.0,
            active_orbit: None,
            flush_ore_before_draw: false,
        }
    }

    pub fn shared_gpu_assets(&self) -> SharedModel3dAssetCache {
        self.gpu.shared_assets()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.models.is_empty()
    }

    /// Returns `true` iff at least one live `<model3d>` node currently exists in
    /// the scene (ignoring retired slots retained for reuse).
    #[inline]
    pub fn has_live_models(&self) -> bool {
        !self.node_to_model.is_empty()
    }

    #[inline]
    pub fn pixel_ratio(&self) -> f32 {
        self.pixel_ratio
    }

    /// Update the display scale (`pixel_ratio`) for all `<model3d>` offscreen targets.
    pub fn set_pixel_ratio(&mut self, pixel_ratio: f32) -> bool {
        let pr = if pixel_ratio.is_finite() && pixel_ratio > 0.0 {
            pixel_ratio.clamp(0.5, 4.0)
        } else {
            1.0
        };
        if (self.pixel_ratio - pr).abs() <= 1e-4 {
            return false;
        }
        self.pixel_ratio = pr;
        for entry in &mut self.models {
            if !entry.alive {
                continue;
            }
            entry.dirty = true;
        }
        true
    }

    /// Validates that `glb_bytes` parses and bakes cleanly as a binary glTF asset
    /// without packing discarded GPU vertex/index staging buffers.
    pub fn validate_glb(glb_bytes: &[u8]) -> Result<(), String> {
        let model = nux_model3d::read(glb_bytes).map_err(|e| e.to_string())?;
        let _ = try_bake_model(&model).map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Parses, validates, and bakes `glb_bytes` into a reusable [`Arc<BakedModel3d>`].
    pub fn bake_glb(glb_bytes: &[u8]) -> Result<Arc<BakedModel3d>, String> {
        BakedModel3d::from_glb(glb_bytes)
    }

    /// Parses, validates, and bakes `glb_bytes` with caller-supplied pre-decoded
    /// straight-alpha RGBA8 textures into a reusable [`Arc<BakedModel3d>`],
    /// without invoking software image decoders.
    pub fn bake_glb_with_images(
        glb_bytes: &[u8],
        images: Vec<Option<DecodedTextureImage>>,
    ) -> Result<Arc<BakedModel3d>, String> {
        BakedModel3d::from_glb_with_images(glb_bytes, images)
    }

    /// Registers a pre-baked [`Arc<BakedModel3d>`] with a monotonic `revision` tag
    /// without re-parsing `.glb` or re-decoding embedded PBR textures.
    pub fn register_baked_asset_revision(
        &mut self,
        asset_id: u32,
        name: impl Into<String>,
        baked_asset: Arc<BakedModel3d>,
        revision: u64,
    ) -> Arc<Model> {
        self.register_baked_asset_revision_inner(asset_id, name.into(), baked_asset, revision, true)
            .0
    }

    pub(crate) fn register_baked_asset_revision_with_status(
        &mut self,
        asset_id: u32,
        name: impl Into<String>,
        baked_asset: Arc<BakedModel3d>,
        revision: u64,
    ) -> (Arc<Model>, bool) {
        self.register_baked_asset_revision_inner(asset_id, name.into(), baked_asset, revision, true)
    }

    /// Registers a pre-baked [`Arc<BakedModel3d>`] without scanning `self.models`
    /// so bulk synchronization can resolve all live model bindings in a single
    /// O(nodes) pass via [`Self::rebind_live_models_after_bulk_sync`].
    pub(crate) fn register_baked_asset_revision_deferred(
        &mut self,
        asset_id: u32,
        name: impl Into<String>,
        baked_asset: Arc<BakedModel3d>,
        revision: u64,
    ) -> (Arc<Model>, bool) {
        self.register_baked_asset_revision_inner(
            asset_id,
            name.into(),
            baked_asset,
            revision,
            false,
        )
    }

    fn update_existing_asset_alias(
        &mut self,
        asset_id: u32,
        name: String,
        rebind_models: bool,
    ) -> Option<(Arc<Model>, bool)> {
        let existing = self.assets.get_mut(&asset_id)?;
        let mut alias_changed = existing.name != name;
        if !existing.name.is_empty()
            && existing.name != name
            && self.asset_names.get(&existing.name) == Some(asset_id)
        {
            self.asset_names.remove(&existing.name);
            alias_changed = true;
        }
        if !name.is_empty() {
            let prev_owner = self.asset_names.insert(name.clone(), asset_id);
            if prev_owner != Some(asset_id) {
                alias_changed = true;
            }
        }
        if alias_changed {
            existing.name = name;
        }
        let model = Arc::clone(&existing.model);
        if rebind_models {
            self.rebind_live_models_for_asset(None);
        }
        Some((model, alias_changed))
    }

    fn rebind_live_models_for_asset(&mut self, changed_asset_id: Option<u32>) {
        for m in &mut self.models {
            if !m.alive {
                continue;
            }
            if let Some(m_name) = m.asset_name.as_deref() {
                let resolved = self.asset_names.get(m_name);
                if m.asset_id != resolved || (changed_asset_id.is_some() && resolved == changed_asset_id) {
                    m.asset_id = resolved;
                    m.dirty = true;
                    m.last_error = None;
                }
            } else if changed_asset_id.is_some() && m.asset_id == changed_asset_id {
                m.dirty = true;
                m.last_error = None;
            }
        }
    }

    fn register_baked_asset_revision_inner(
        &mut self,
        asset_id: u32,
        name: String,
        baked_asset: Arc<BakedModel3d>,
        revision: u64,
        rebind_models: bool,
    ) -> (Arc<Model>, bool) {
        if revision != 0
            && self
                .assets
                .get(&asset_id)
                .is_some_and(|e| e.revision == revision && Arc::ptr_eq(&e.baked, &baked_asset.baked))
            && let Some(hit) = self.update_existing_asset_alias(asset_id, name.clone(), rebind_models)
        {
            return hit;
        }

        if let Some(prev) = self.assets.get(&asset_id)
            && !prev.name.is_empty()
            && prev.name != name
            && self.asset_names.get(&prev.name) == Some(asset_id)
        {
            self.asset_names.remove(&prev.name);
        }
        if !name.is_empty() {
            self.asset_names.insert(name.clone(), asset_id);
        }
        self.gpu.invalidate_asset(asset_id);
        let model = Arc::clone(&baked_asset.model);
        self.assets.insert(
            asset_id,
            RegisteredModel3dAsset {
                asset_id,
                name: name.clone(),
                revision,
                model: Arc::clone(&baked_asset.model),
                baked: Arc::clone(&baked_asset.baked),
                baked_bytes: Arc::clone(&baked_asset.baked_bytes),
                gpu_deform_cache: Arc::clone(&baked_asset.gpu_deform_cache),
                base_gpu_bytes: baked_asset.base_gpu_bytes,
                shadow_prim: Arc::clone(&baked_asset.shadow_prim),
                shadow_image: Arc::clone(&baked_asset.shadow_image),
                shadow_center: baked_asset.shadow_center,
            },
        );
        if rebind_models {
            self.rebind_live_models_for_asset(Some(asset_id));
        }
        (model, true)
    }

    /// Resolve name-bound and changed-asset `<model3d>` entries in a single
    /// O(nodes) pass after bulk asset registration. Returns `true` if any live
    /// model entry was updated.
    pub(crate) fn rebind_live_models_after_bulk_sync(
        &mut self,
        changed_asset_ids: &CompactU64HashSet<u32>,
    ) -> bool {
        if self.models.is_empty() {
            return false;
        }
        let mut updated = false;
        for m in &mut self.models {
            if !m.alive {
                continue;
            }
            if let Some(name) = m.asset_name.as_deref() {
                let resolved = self.asset_names.get(name);
                let changed = resolved.is_some_and(|id| changed_asset_ids.contains(&id));
                if m.asset_id != resolved || changed {
                    m.asset_id = resolved;
                    m.dirty = true;
                    m.last_error = None;
                    updated = true;
                }
            } else if let Some(aid) = m.asset_id
                && changed_asset_ids.contains(&aid)
            {
                m.dirty = true;
                m.last_error = None;
                updated = true;
            }
        }
        updated
    }

    /// Registers and parses a `.glb` (or self-contained `.gltf`) asset by `asset_id` and `name`.
    pub fn register_glb_asset(
        &mut self,
        asset_id: u32,
        name: impl Into<String>,
        glb_bytes: &[u8],
    ) -> Result<Arc<Model>, String> {
        self.register_glb_asset_revision(asset_id, name, glb_bytes, 0)
    }

    /// Registers and parses a `.glb` asset with a monotonic `revision` tag so
    /// repeated scene syncs skip unchanged assets.
    pub fn register_glb_asset_revision(
        &mut self,
        asset_id: u32,
        name: impl Into<String>,
        glb_bytes: &[u8],
        revision: u64,
    ) -> Result<Arc<Model>, String> {
        self.register_glb_asset_revision_with_status(asset_id, name, glb_bytes, revision)
            .map(|(model, _)| model)
    }

    pub(crate) fn register_glb_asset_revision_with_status(
        &mut self,
        asset_id: u32,
        name: impl Into<String>,
        glb_bytes: &[u8],
        revision: u64,
    ) -> Result<(Arc<Model>, bool), String> {
        self.register_glb_asset_revision_with_status_inner(asset_id, name.into(), glb_bytes, revision)
    }

    fn register_glb_asset_revision_with_status_inner(
        &mut self,
        asset_id: u32,
        name: String,
        glb_bytes: &[u8],
        revision: u64,
    ) -> Result<(Arc<Model>, bool), String> {
        if revision != 0
            && self
                .assets
                .get(&asset_id)
                .is_some_and(|e| e.revision == revision)
            && let Some(hit) = self.update_existing_asset_alias(asset_id, name.clone(), true)
        {
            return Ok(hit);
        }
        let baked_asset = BakedModel3d::from_glb(glb_bytes)?;
        Ok(self.register_baked_asset_revision_inner(asset_id, name, baked_asset, revision, true))
    }

    pub fn registered_asset(&self, asset_id: u32) -> Option<&RegisteredModel3dAsset> {
        self.assets.get(&asset_id)
    }

    #[inline]
    pub fn has_cached_assets(&self) -> bool {
        !self.assets.is_empty()
    }

    /// Evict cached CPU and GPU state for `asset_id` when its stored revision is
    /// superseded by `current_revision` (used when a retired 3D scene skips
    /// eager re-baking of replacement `.glb` assets).
    pub fn evict_superseded_asset(&mut self, asset_id: u32, current_revision: u64) -> bool {
        let superseded = self
            .assets
            .get(&asset_id)
            .is_some_and(|existing| existing.revision != current_revision);
        if !superseded {
            return false;
        }
        if let Some(removed) = self.assets.remove(&asset_id)
            && !removed.name.is_empty()
            && self.asset_names.get(&removed.name) == Some(asset_id)
        {
            self.asset_names.remove(&removed.name);
        }
        self.gpu.invalidate_asset(asset_id);
        true
    }

    pub fn alloc_model(&mut self, node: NodeIdx) -> Model3dId {
        let entry = Model3dEntry {
            alive: true,
            node,
            name: String::new(),
            asset_id: None,
            asset_name: None,
            yaw: 0.0,
            pitch: 0.0,
            distance: 2.5,
            fov: 35.0,
            orbit_enabled: false,
            auto_rotate_speed: 0.0,
            environment_preset: Model3dEnvironmentPreset::Studio,
            exposure: 1.0,
            tone_mapping: Model3dToneMapping::AgX,
            animation_clip: String::new(),
            animation_time: 0.0,
            paused: false,
            shadow: false,
            orbit_vel_yaw: 0.0,
            orbit_vel_pitch: 0.0,
            pending_drag_dyaw: 0.0,
            pending_drag_dpitch: 0.0,
            drag_idle_time: 0.0,
            drag_moved_this_step: false,
            dragging: false,
            dirty: true,
            draw_count: 0,
            last_error: None,
            surface: Model3dSurfaceState::default(),
        };
        let id = if let Some(reused) = self.free_models.pop() {
            if let Some(slot) = self.models.get_mut(reused.as_usize()) {
                *slot = entry;
            }
            reused
        } else {
            let id = Model3dId(self.models.len() as u32);
            self.models.push(entry);
            id
        };
        self.node_to_model.insert(node, id);
        id
    }

    pub fn retire_model(&mut self, id: Model3dId) {
        let Some(m) = self.models.get_mut(id.as_usize()) else {
            return;
        };
        if !m.alive {
            return;
        }
        m.alive = false;
        m.surface = Model3dSurfaceState::default();
        if self.active_orbit.is_some_and(|(n, ..)| n == m.node) {
            self.active_orbit = None;
        }
        self.node_to_model.remove(&m.node);
        self.free_models.push(id);
    }

    pub fn model(&self, id: Model3dId) -> Option<&Model3dEntry> {
        self.models.get(id.as_usize()).filter(|m| m.alive)
    }

    pub fn model_mut(&mut self, id: Model3dId) -> Option<&mut Model3dEntry> {
        self.models.get_mut(id.as_usize()).filter(|m| m.alive)
    }

    pub fn set_model_property(
        &mut self,
        id: Model3dId,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let resolved_asset = if property == PROP_MODEL3D_ASSET_ID {
            Some(match value {
                BorrowedValue::Unsigned(v) => (if v == u32::MAX { None } else { Some(v) }, None),
                BorrowedValue::Asset(name) | BorrowedValue::Text(name) => {
                    (self.asset_names.get(name), Some(name.to_owned()))
                }
                _ => (None, None),
            })
        } else {
            None
        };
        let Some(m) = self.models.get_mut(id.as_usize()).filter(|m| m.alive) else {
            return false;
        };
        let num = |v: BorrowedValue<'_>| match v {
            BorrowedValue::Number(f) if f.is_finite() => Some(f),
            BorrowedValue::Unsigned(u) => Some(u as f32),
            _ => None,
        };
        let as_bool = |v: BorrowedValue<'_>| match v {
            BorrowedValue::Bool(b) => Some(b),
            BorrowedValue::Unsigned(u) => Some(u != 0),
            BorrowedValue::Number(f) if f.is_finite() => Some(f != 0.0),
            _ => None,
        };
        match property {
            PROP_COMPONENT_NAME => {
                if let BorrowedValue::Text(name) = value {
                    m.name = name.to_owned();
                    return true;
                }
            }
            PROP_MODEL3D_ASSET_ID => {
                if let Some((aid, aname)) = resolved_asset {
                    m.asset_id = aid;
                    m.asset_name = aname;
                    m.dirty = true;
                    return true;
                }
            }
            PROP_MODEL3D_YAW => {
                if let Some(v) = num(value) {
                    m.yaw = v;
                    m.dirty = true;
                    return true;
                }
            }
            PROP_MODEL3D_PITCH => {
                if let Some(v) = num(value) {
                    m.pitch = v.clamp(-85.0, 85.0);
                    m.dirty = true;
                    return true;
                }
            }
            PROP_MODEL3D_DISTANCE => {
                if let Some(v) = num(value) {
                    m.distance = v.clamp(0.25, 100.0);
                    m.dirty = true;
                    return true;
                }
            }
            PROP_MODEL3D_FOV => {
                if let Some(v) = num(value) {
                    m.fov = v.clamp(10.0, 120.0);
                    m.dirty = true;
                    return true;
                }
            }
            PROP_MODEL3D_ORBIT_ENABLED => {
                if let Some(b) = as_bool(value) {
                    m.orbit_enabled = b;
                    return true;
                }
            }
            PROP_MODEL3D_AUTO_ROTATE_SPEED => {
                if let Some(v) = num(value) {
                    m.auto_rotate_speed = v;
                    m.dirty = true;
                    return true;
                }
            }
            PROP_MODEL3D_ENVIRONMENT_PRESET => {
                if let BorrowedValue::Unsigned(v) = value {
                    m.environment_preset = Model3dEnvironmentPreset::from_u32(v);
                    m.dirty = true;
                    return true;
                }
            }
            PROP_MODEL3D_EXPOSURE => {
                if let Some(v) = num(value) {
                    m.exposure = v.clamp(0.0, 16.0);
                    m.dirty = true;
                    return true;
                }
            }
            PROP_MODEL3D_TONE_MAPPING => {
                if let BorrowedValue::Unsigned(v) = value {
                    m.tone_mapping = Model3dToneMapping::from_u32(v);
                    m.dirty = true;
                    return true;
                }
            }
            PROP_MODEL3D_ANIMATION_CLIP => {
                if let BorrowedValue::Text(clip) = value {
                    m.animation_clip = clip.to_owned();
                    m.dirty = true;
                    return true;
                }
            }
            PROP_MODEL3D_ANIMATION_TIME => {
                if let Some(v) = num(value) {
                    m.animation_time = v.max(0.0);
                    m.dirty = true;
                    return true;
                }
            }
            PROP_MODEL3D_PAUSED => {
                if let Some(b) = as_bool(value) {
                    m.paused = b;
                    m.dirty = true;
                    return true;
                }
            }
            PROP_MODEL3D_SHADOW => {
                if let Some(b) = as_bool(value) {
                    m.shadow = b;
                    m.dirty = true;
                    return true;
                }
            }
            _ => {}
        }
        false
    }

    /// Applies an interactive pointer orbit drag delta in pixels on `node`
    /// (when `orbit_enabled == true`), returning true if it changed orientation.
    pub fn apply_orbit_drag(
        &mut self,
        node: NodeIdx,
        dx_px: f32,
        dy_px: f32,
        viewport_height: f32,
        dt: f32,
    ) -> bool {
        let Some(id) = self.node_to_model.get(&node) else {
            return false;
        };
        let Some(m) = self.models.get_mut(id.as_usize()).filter(|m| m.alive) else {
            return false;
        };
        if !m.orbit_enabled || viewport_height <= 0.0 {
            return false;
        }
        // Full drag across viewport height = 360 deg turn (matching nux-model3d::orbit).
        let deg_per_px = 360.0 / viewport_height;
        let dyaw = dx_px * deg_per_px;
        let dpitch = dy_px * deg_per_px;
        m.yaw = (m.yaw + dyaw).rem_euclid(360.0);
        m.pitch = (m.pitch + dpitch).clamp(-85.0, 85.0);
        m.dragging = true;
        if dt > 1e-4 {
            m.orbit_vel_yaw = (dyaw / dt).clamp(-1800.0, 1800.0);
            m.orbit_vel_pitch = (dpitch / dt).clamp(-1800.0, 1800.0);
            m.pending_drag_dyaw = 0.0;
            m.pending_drag_dpitch = 0.0;
            m.drag_idle_time = 0.0;
            m.drag_moved_this_step = true;
        } else if dyaw.abs() > 1e-6 || dpitch.abs() > 1e-6 {
            // Preserve drag delta across separate C API `step(dt)` calls where a
            // single `pointer_move` arrives with `dt == 0.0`.
            m.pending_drag_dyaw += dyaw;
            m.pending_drag_dpitch += dpitch;
            m.drag_idle_time = 0.0;
            m.drag_moved_this_step = true;
        }
        m.dirty = true;
        true
    }

    /// Maximum idle time between the last drag move and pointer release before
    /// orbit fling velocity is discarded (150ms recency window).
    pub const ORBIT_DRAG_RECENCY_WINDOW_SEC: f32 = 0.15;

    pub fn end_orbit_drag(&mut self, node: NodeIdx) {
        self.end_orbit_drag_with_idle(node, 0.0);
    }

    pub fn end_orbit_drag_with_idle(&mut self, node: NodeIdx, release_idle_dt: f32) {
        if let Some(id) = self.node_to_model.get(&node)
            && let Some(m) = self.models.get_mut(id.as_usize()).filter(|m| m.alive)
        {
            let extra_idle = if release_idle_dt.is_finite() && release_idle_dt > 0.0 {
                release_idle_dt
            } else {
                0.0
            };
            let effective_idle = m.drag_idle_time.max(extra_idle);
            if effective_idle > Self::ORBIT_DRAG_RECENCY_WINDOW_SEC {
                m.orbit_vel_yaw = 0.0;
                m.orbit_vel_pitch = 0.0;
                m.pending_drag_dyaw = 0.0;
                m.pending_drag_dpitch = 0.0;
            } else if m.pending_drag_dyaw.abs() > 1e-6 || m.pending_drag_dpitch.abs() > 1e-6 {
                const FALLBACK_STEP_DT: f32 = 1.0 / 60.0;
                m.orbit_vel_yaw = (m.pending_drag_dyaw / FALLBACK_STEP_DT).clamp(-1800.0, 1800.0);
                m.orbit_vel_pitch =
                    (m.pending_drag_dpitch / FALLBACK_STEP_DT).clamp(-1800.0, 1800.0);
                m.pending_drag_dyaw = 0.0;
                m.pending_drag_dpitch = 0.0;
            } else if extra_idle > m.drag_idle_time {
                let decay = (-6.0 * (extra_idle - m.drag_idle_time)).exp();
                m.orbit_vel_yaw *= decay;
                m.orbit_vel_pitch *= decay;
            }
            m.dragging = false;
            m.drag_idle_time = 0.0;
            m.drag_moved_this_step = false;
        }
    }

    /// Returns true if `node` is a live, awake, visible `<model3d>` with orbit enabled.
    pub fn can_orbit_node(&self, node: NodeIdx, tree: &TreeTable) -> bool {
        if self.active_orbit.is_some() {
            return false;
        }
        let Some(id) = self.node_to_model.get(&node) else {
            return false;
        };
        let Some(m) = self
            .models
            .get(id.as_usize())
            .filter(|m| m.alive && m.orbit_enabled)
        else {
            return false;
        };
        tree.node_is_awake_in_tree(m.node) && tree.node_is_css_visible(m.node)
    }

    /// Captures pointer-down on the specific hit-tested `<model3d>` `node`
    /// (arbitrated through `InputTable::hit_test` so clipped or covered models
    /// never steal presses).
    pub fn pointer_down_for_node(
        &mut self,
        node: NodeIdx,
        x: f32,
        y: f32,
        pointer_id: i32,
        tree: &TreeTable,
        layout: &crate::layout::LayoutTable,
        transforms: &crate::transform::TransformTable,
    ) -> Option<NodeIdx> {
        if !self.can_orbit_node(node, tree) {
            return None;
        }
        let leaf = layout.leaf_solved_rect(node);
        let height = if leaf.height > 0.0 {
            leaf.height
        } else {
            let th = transforms
                .height
                .get(node.as_usize())
                .copied()
                .unwrap_or(0.0);
            if th > 0.0 {
                th
            } else {
                let parent = tree.parent(node);
                if parent.is_some() && tree.kind(parent).is_layout_box() {
                    layout
                        .solved_rect(crate::id::BoxId(tree.payload(parent)))
                        .height
                } else {
                    0.0
                }
            }
        };
        if height <= 0.0 {
            return None;
        }
        if let Some(id) = self.node_to_model.get(&node)
            && let Some(m) = self.models.get_mut(id.as_usize())
        {
            m.dragging = true;
            m.orbit_vel_yaw = 0.0;
            m.orbit_vel_pitch = 0.0;
            m.pending_drag_dyaw = 0.0;
            m.pending_drag_dpitch = 0.0;
            m.drag_idle_time = 0.0;
            m.drag_moved_this_step = false;
        }
        self.active_orbit = Some((node, pointer_id, x, y, height));
        Some(node)
    }

    /// Captures pointer-down on the topmost live, awake, visible `<model3d>`
    /// whose `orbit_enabled == true` and whose parent layout box contains `(x, y)`.
    pub fn pointer_down(
        &mut self,
        x: f32,
        y: f32,
        pointer_id: i32,
        tree: &TreeTable,
        layout: &crate::layout::LayoutTable,
        transforms: &crate::transform::TransformTable,
    ) -> Option<NodeIdx> {
        if self.models.is_empty() || self.active_orbit.is_some() {
            return None;
        }
        let mut hit: Option<(NodeIdx, f32)> = None;
        for m in self.models.iter().rev() {
            if !m.alive || !m.orbit_enabled {
                continue;
            }
            let box_node = tree.parent(m.node);
            if !box_node.is_some() || !tree.kind(box_node).is_layout_box() {
                continue;
            }
            if !tree.node_is_awake_in_tree(box_node) || !tree.node_is_css_visible(box_node) {
                continue;
            }
            let rect = layout.solved_rect(crate::id::BoxId(tree.payload(box_node)));
            if rect.width <= 0.0 || rect.height <= 0.0 {
                continue;
            }
            let world = transforms.world(box_node);
            let mut inv = Mat2D::default();
            if !world.invert(&mut inv) {
                continue;
            }
            let mv = inv.values();
            let lx = mv[0] * x + mv[2] * y + mv[4];
            let ly = mv[1] * x + mv[3] * y + mv[5];
            if lx >= 0.0 && lx <= rect.width && ly >= 0.0 && ly <= rect.height {
                hit = Some((m.node, rect.height));
                break;
            }
        }
        let (node, height) = hit?;
        if let Some(id) = self.node_to_model.get(&node)
            && let Some(m) = self.models.get_mut(id.as_usize())
        {
            m.dragging = true;
            m.orbit_vel_yaw = 0.0;
            m.orbit_vel_pitch = 0.0;
            m.pending_drag_dyaw = 0.0;
            m.pending_drag_dpitch = 0.0;
            m.drag_idle_time = 0.0;
            m.drag_moved_this_step = false;
        }
        self.active_orbit = Some((node, pointer_id, x, y, height));
        Some(node)
    }

    /// Returns `true` if `pointer_id` is currently captured by an interactive orbit drag.
    pub fn is_orbit_pointer(&self, pointer_id: i32) -> bool {
        self.active_orbit
            .is_some_and(|(_, cap_id, ..)| cap_id == pointer_id)
    }

    /// Updates an active interactive `<model3d>` orbit drag on pointer move.
    pub fn pointer_move(&mut self, x: f32, y: f32, dt: f32, pointer_id: i32) -> Option<NodeIdx> {
        let (node, cap_id, last_x, last_y, height) = self.active_orbit?;
        if cap_id != pointer_id {
            return None;
        }
        let dx = x - last_x;
        let dy = y - last_y;
        self.active_orbit = Some((node, cap_id, x, y, height));
        self.apply_orbit_drag(node, dx, dy, height, dt);
        Some(node)
    }

    /// Releases an active `<model3d>` orbit drag (preserving velocity for coasting inertia).
    pub fn pointer_up(&mut self, pointer_id: i32) -> Option<NodeIdx> {
        self.pointer_up_with_idle(pointer_id, 0.0)
    }

    /// Releases an active `<model3d>` orbit drag, accounting for `release_idle_dt`
    /// elapsed since the pointer's last move timestamp.
    pub fn pointer_up_with_idle(
        &mut self,
        pointer_id: i32,
        release_idle_dt: f32,
    ) -> Option<NodeIdx> {
        let (node, cap_id, ..) = self.active_orbit?;
        if cap_id != pointer_id {
            return None;
        }
        self.active_orbit = None;
        self.end_orbit_drag_with_idle(node, release_idle_dt);
        Some(node)
    }

    /// Cancels any active `<model3d>` orbit drag without coasting inertia.
    pub fn pointer_cancel(&mut self, pointer_id: Option<i32>) {
        let Some((node, cap_id, ..)) = self.active_orbit else {
            return;
        };
        if pointer_id.is_some_and(|id| id != cap_id) {
            return;
        }
        self.active_orbit = None;
        if let Some(id) = self.node_to_model.get(&node)
            && let Some(m) = self.models.get_mut(id.as_usize()).filter(|m| m.alive)
        {
            m.dragging = false;
            m.orbit_vel_yaw = 0.0;
            m.orbit_vel_pitch = 0.0;
            m.pending_drag_dyaw = 0.0;
            m.pending_drag_dpitch = 0.0;
            m.drag_idle_time = 0.0;
            m.drag_moved_this_step = false;
        }
    }

    /// Returns true if any live, awake, unpaused model has active motion
    /// (auto-rotation, post-release orbit inertia, or a matching glTF clip).
    pub fn has_active_motion(&self, tree: &TreeTable) -> bool {
        self.models.iter().any(|m| {
            if !m.alive || m.paused || !tree.node_is_awake_in_tree(m.node) {
                return false;
            }
            let auto_rot = m.auto_rotate_speed.abs() > 1e-4 && !m.dragging;
            let coast =
                !m.dragging && (m.orbit_vel_yaw.abs() > 1.0 || m.orbit_vel_pitch.abs() > 1.0);
            let clip = !m.animation_clip.is_empty()
                && m.asset_id
                    .and_then(|aid| self.assets.get(&aid))
                    .is_some_and(|asset| {
                        asset.model.animations.iter().any(|a| {
                            a.name.as_deref() == Some(m.animation_clip.as_str()) && a.duration > 0.0
                        })
                    });
            auto_rot || coast || clip
        })
    }

    /// Advances auto-rotation, orbit inertia decay, and glTF animation clips ONLY
    /// for live, awake, unpaused models with active motion. Static models cost 0.
    /// When `dt == 0.0`, reports active motion (`needs_redraw`) without mutating pose.
    pub fn advance(&mut self, dt: f32, tree: &TreeTable) -> Model3dAdvanceStats {
        if self.models.is_empty() || !dt.is_finite() || dt < 0.0 {
            return Model3dAdvanceStats::default();
        }
        if dt == 0.0 {
            let has_motion = self.has_active_motion(tree);
            return Model3dAdvanceStats {
                ticked: usize::from(has_motion),
                needs_redraw: has_motion,
            };
        }
        let mut stats = Model3dAdvanceStats::default();
        for m in &mut self.models {
            if !m.alive || m.paused {
                continue;
            }
            if !tree.node_is_awake_in_tree(m.node) {
                continue;
            }
            if m.dragging {
                if m.pending_drag_dyaw.abs() > 1e-6 || m.pending_drag_dpitch.abs() > 1e-6 {
                    m.orbit_vel_yaw = (m.pending_drag_dyaw / dt).clamp(-1800.0, 1800.0);
                    m.orbit_vel_pitch = (m.pending_drag_dpitch / dt).clamp(-1800.0, 1800.0);
                    m.pending_drag_dyaw = 0.0;
                    m.pending_drag_dpitch = 0.0;
                    m.drag_idle_time = 0.0;
                    m.drag_moved_this_step = false;
                } else if m.drag_moved_this_step {
                    // Velocity was updated by a pointer_move in this same step; preserve it
                    // intact for a pointer_up arriving on the next step.
                    m.drag_moved_this_step = false;
                } else if m.orbit_vel_yaw != 0.0 || m.orbit_vel_pitch != 0.0 {
                    // Short recency decay window while finger pauses before pointer_up.
                    m.drag_idle_time += dt;
                    if m.drag_idle_time > Self::ORBIT_DRAG_RECENCY_WINDOW_SEC {
                        m.orbit_vel_yaw = 0.0;
                        m.orbit_vel_pitch = 0.0;
                    } else {
                        let decay = (-6.0 * dt).exp();
                        m.orbit_vel_yaw *= decay;
                        m.orbit_vel_pitch *= decay;
                    }
                }
            }
            let mut moved = false;
            if m.auto_rotate_speed.abs() > 1e-4 && !m.dragging {
                m.yaw = (m.yaw + m.auto_rotate_speed * dt).rem_euclid(360.0);
                moved = true;
            }
            if !m.dragging && (m.orbit_vel_yaw.abs() > 1.0 || m.orbit_vel_pitch.abs() > 1.0) {
                m.yaw = (m.yaw + m.orbit_vel_yaw * dt).rem_euclid(360.0);
                m.pitch = (m.pitch + m.orbit_vel_pitch * dt).clamp(-85.0, 85.0);
                let decay = (-4.5 * dt).exp();
                m.orbit_vel_yaw *= decay;
                m.orbit_vel_pitch *= decay;
                if m.orbit_vel_yaw.abs() <= 1.0 {
                    m.orbit_vel_yaw = 0.0;
                }
                if m.orbit_vel_pitch.abs() <= 1.0 {
                    m.orbit_vel_pitch = 0.0;
                }
                moved = true;
            }
            if !m.animation_clip.is_empty()
                && let Some(asset) = m.asset_id.and_then(|aid| self.assets.get(&aid))
                && let Some(anim) = asset
                    .model
                    .animations
                    .iter()
                    .find(|a| a.name.as_deref() == Some(m.animation_clip.as_str()))
            {
                let dur = anim.duration;
                if dur > 0.0 {
                    m.animation_time = (m.animation_time + dt) % dur;
                    moved = true;
                }
            }
            if moved {
                m.dirty = true;
                stats.ticked += 1;
                stats.needs_redraw = true;
            }
        }
        stats
    }
}

/// One prepared `<model3d>` draw submission for a single rendered frame.
#[derive(Clone, Debug)]
pub(crate) struct FrameDrawItem {
    pub mesh_index: usize,
    pub ubo_bytes: [u8; MODEL3D_UBO_BYTE_SIZE],
    pub alpha_blend: bool,
    pub double_sided: bool,
    pub mirrored: bool,
    pub sort_depth: f32,
    pub dynamic_vertex_slot: Option<usize>,
    pub base_color_texture: Option<usize>,
    pub metallic_roughness_texture: Option<usize>,
    pub emissive_texture: Option<usize>,
    pub normal_texture: Option<usize>,
    pub occlusion_texture: Option<usize>,
}

/// Complete frame draw plan produced by [`Model3dTable::build_frame_plan`] and
/// submitted directly to [`Model3dGpuCache::execute_pass`].
#[derive(Clone, Debug)]
pub(crate) struct FrameDrawPlan {
    pub items: Vec<FrameDrawItem>,
    pub dynamic_vertex_streams: Vec<Vec<u8>>,
    pub shadow_prim_index: usize,
    pub shadow_texture_index: usize,
}

impl Model3dTable {
    /// Evaluates camera, animation pose (transforms, skinning, morph targets),
    /// deduplicated/budgeted dynamic vertex streams, and optional ground contact
    /// shadow draw for `id`.
    pub(crate) fn build_frame_plan(&self, id: Model3dId, aspect: f32) -> Option<FrameDrawPlan> {
        let entry = self.models.get(id.as_usize()).filter(|m| m.alive)?;
        let aid = entry.asset_id?;
        let asset = self.assets.get(&aid)?;

        let (view, view_proj, eye) =
            orbit_camera_matrices(entry.yaw, entry.pitch, entry.distance, entry.fov, aspect);
        let norm_mat = asset.baked.normalization_matrix();

        // Evaluate animated node world matrices and morph target weights if an
        // active animation clip matches.
        let active_anim_idx = if !entry.animation_clip.is_empty() {
            asset
                .model
                .animations
                .iter()
                .position(|a| a.name.as_deref() == Some(entry.animation_clip.as_str()))
        } else {
            None
        };
        let evaluated_pose = active_anim_idx
            .map(|anim_idx| pose::evaluate(&asset.model, anim_idx, entry.animation_time));
        let animated_worlds = evaluated_pose
            .as_ref()
            .map(|p| asset.model.world_matrices(&p.locals));

        let env_preset = entry.environment_preset as u8;
        let tone_map = entry.tone_mapping as u8;
        let exposure = entry.exposure;
        let emit_shadow = entry.shadow;

        // If an animation clip is playing, evaluate animated skinning matrices
        // and deform any skinned or morph-animated draw vertices under a single
        // frame-wide vertex budget, sharing deformed streams across identical poses.
        let animated_skins: Vec<Vec<model_math::Matrix>> = if let Some(ref worlds) = animated_worlds
        {
            (0..asset.model.skins.len())
                .map(|s| skin_matrices(&asset.model, s, worlds))
                .collect()
        } else {
            Vec::new()
        };
        let active_anim = active_anim_idx.and_then(|idx| asset.model.animations.get(idx));
        // Index weight-animated nodes once per frame instead of scanning channels per draw.
        let mut weight_animated_nodes: Vec<bool> = Vec::new();
        if let Some(anim) = active_anim {
            for ch in &anim.channels {
                if ch.path == AnimationPath::Weights {
                    if weight_animated_nodes.is_empty() {
                        weight_animated_nodes.resize(asset.model.nodes.len(), false);
                    }
                    if let Some(slot) = weight_animated_nodes.get_mut(ch.node) {
                        *slot = true;
                    }
                }
            }
        }

        let extra_draws = usize::from(emit_shadow);
        let mut items: Vec<FrameDrawItem> =
            Vec::with_capacity(asset.baked.draws.len() + extra_draws);
        let mut dynamic_vertex_streams: Vec<Vec<u8>> = Vec::new();
        type DeformCacheKey = (usize, usize, Option<usize>, Vec<u32>);
        let mut deformed_cache: CompactKeyHashMap<DeformCacheKey, (usize, [f32; 3])> =
            CompactKeyHashMap::new();
        let mut remaining_dynamic_vertices = MAX_BAKED_VERTICES;

        let canonical_weight_bits = |weights: Option<&[f32]>| -> Vec<u32> {
            weights
                .unwrap_or(&[])
                .iter()
                .map(|&w| {
                    if !w.is_finite() || w == 0.0 {
                        0u32
                    } else {
                        w.to_bits()
                    }
                })
                .collect()
        };

        for draw in &asset.baked.draws {
            let draw_weights = evaluated_pose
                .as_ref()
                .and_then(|p| p.weights.get(draw.node))
                .map(Vec::as_slice);
            let node_has_animated_weights = weight_animated_nodes
                .get(draw.node)
                .copied()
                .unwrap_or(false);

            let (raw_world, mirrored, dyn_slot, deformed_center) = if let Some(skin_idx) = draw.skin
            {
                let (slot, center) = if let Some(mats) = animated_skins.get(skin_idx)
                    && let Some(baked_mesh) = asset.baked.meshes.get(draw.mesh_index)
                    && let Some(mesh) = asset.model.meshes.get(baked_mesh.mesh)
                    && let Some(prim) = mesh.primitives.get(baked_mesh.primitive)
                {
                    let key = (
                        baked_mesh.mesh,
                        baked_mesh.primitive,
                        Some(skin_idx),
                        canonical_weight_bits(draw_weights),
                    );
                    if let Some(&(cached_slot, cached_center)) = deformed_cache.get(&key) {
                        (Some(cached_slot), Some(cached_center))
                    } else if let Ok((verts, _, center)) = bake_primitive_deformed(
                        prim,
                        draw_weights,
                        Some(mats),
                        remaining_dynamic_vertices,
                        MAX_BAKED_INDICES,
                    ) {
                        remaining_dynamic_vertices =
                            remaining_dynamic_vertices.saturating_sub(verts.len());
                        let mut bytes = Vec::with_capacity(
                            verts.len() * nux_model3d::bake::PbrVertex::STRIDE_BYTES,
                        );
                        for v in &verts {
                            bytes.extend_from_slice(&v.to_le_bytes());
                        }
                        let slot = dynamic_vertex_streams.len();
                        dynamic_vertex_streams.push(bytes);
                        deformed_cache.insert(key, (slot, center));
                        (Some(slot), Some(center))
                    } else {
                        (None, None)
                    }
                } else {
                    (None, None)
                };
                (model_math::IDENTITY, draw.mirrored, slot, center)
            } else {
                let w = animated_worlds
                    .as_ref()
                    .and_then(|worlds| worlds.get(draw.node).copied())
                    .unwrap_or(draw.world);
                let mir = if animated_worlds.is_some() {
                    model_math::determinant3(&w) < 0.0
                } else {
                    draw.mirrored
                };
                let (slot, center) = if node_has_animated_weights
                    && let Some(baked_mesh) = asset.baked.meshes.get(draw.mesh_index)
                    && let Some(mesh) = asset.model.meshes.get(baked_mesh.mesh)
                    && let Some(prim) = mesh.primitives.get(baked_mesh.primitive)
                    && !prim.morph_targets.is_empty()
                {
                    let sampled_bits = canonical_weight_bits(draw_weights);
                    let rest_weights = asset.model.rest_morph_weights(draw.node);
                    let rest_bits = canonical_weight_bits(Some(rest_weights.as_slice()));
                    // Reuse the already-baked rest mesh when sampled weights equal rest weights.
                    if sampled_bits == rest_bits {
                        (None, None)
                    } else {
                        let key = (baked_mesh.mesh, baked_mesh.primitive, None, sampled_bits);
                        if let Some(&(cached_slot, cached_center)) = deformed_cache.get(&key) {
                            (Some(cached_slot), Some(cached_center))
                        } else if let Ok((verts, _, center)) = bake_primitive_deformed(
                            prim,
                            draw_weights,
                            None,
                            remaining_dynamic_vertices,
                            MAX_BAKED_INDICES,
                        ) {
                            remaining_dynamic_vertices =
                                remaining_dynamic_vertices.saturating_sub(verts.len());
                            let mut bytes = Vec::with_capacity(
                                verts.len() * nux_model3d::bake::PbrVertex::STRIDE_BYTES,
                            );
                            for v in &verts {
                                bytes.extend_from_slice(&v.to_le_bytes());
                            }
                            let slot = dynamic_vertex_streams.len();
                            dynamic_vertex_streams.push(bytes);
                            deformed_cache.insert(key, (slot, center));
                            (Some(slot), Some(center))
                        } else {
                            (None, None)
                        }
                    }
                } else {
                    (None, None)
                };
                (w, mir, slot, center)
            };

            let model_mat = model_math::multiply(&norm_mat, &raw_world);
            let local_center = deformed_center.unwrap_or_else(|| {
                asset
                    .baked
                    .meshes
                    .get(draw.mesh_index)
                    .map_or([0.0, 0.0, 0.0], |m| m.local_center)
            });
            let world_center = model_math::transform_point(&model_mat, local_center);
            let sort_depth = view_space_depth(&view, world_center);

            items.push(FrameDrawItem {
                mesh_index: draw.mesh_index,
                ubo_bytes: pack_draw_globals_ubo(
                    draw, &view_proj, &model_mat, eye, exposure, tone_map, env_preset,
                ),
                alpha_blend: draw.alpha_blend,
                double_sided: draw.double_sided,
                mirrored,
                sort_depth,
                dynamic_vertex_slot: dyn_slot,
                base_color_texture: draw.base_color_texture,
                metallic_roughness_texture: draw.metallic_roughness_texture,
                emissive_texture: draw.emissive_texture,
                normal_texture: draw.normal_texture,
                occlusion_texture: draw.occlusion_texture,
            });
        }

        let shadow_prim_index = asset.baked_bytes.len();
        let shadow_texture_index = asset.model.textures.len();
        if emit_shadow {
            items.push(FrameDrawItem {
                mesh_index: shadow_prim_index,
                ubo_bytes: pack_contact_shadow_ubo(&view_proj, eye, tone_map, env_preset),
                alpha_blend: true,
                double_sided: false,
                mirrored: false,
                sort_depth: view_space_depth(&view, asset.shadow_center),
                dynamic_vertex_slot: None,
                base_color_texture: Some(shadow_texture_index),
                metallic_roughness_texture: None,
                emissive_texture: None,
                normal_texture: None,
                occlusion_texture: None,
            });
        }

        Some(FrameDrawPlan {
            items,
            dynamic_vertex_streams,
            shadow_prim_index,
            shadow_texture_index,
        })
    }

    /// Predicts `(pixel_w, pixel_h)` for direct `backdrop-filter` sampling over `<model3d>`.
    pub(crate) fn predict_direct_backdrop_pixel_size(
        &self,
        id: Model3dId,
        width: f32,
        height: f32,
    ) -> Option<(u32, u32)> {
        if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
            return None;
        }
        let m = self.models.get(id.as_usize()).filter(|m| m.alive)?;
        let aid = m.asset_id?;
        if !self.assets.contains_key(&aid) {
            return None;
        }
        let pr = self.pixel_ratio.clamp(0.5, 4.0);
        let pixel_w = ((width * pr).round() as u32).clamp(1, 4096);
        let pixel_h = ((height * pr).round() as u32).clamp(1, 4096);
        Some((pixel_w, pixel_h))
    }

    /// Evaluates and draws a `Model3d` node at `(width, height)` with `world` transform.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_model(
        &mut self,
        id: Model3dId,
        width: f32,
        height: f32,
        world: Mat2D,
        opacity: f32,
        renderer: &mut dyn Renderer,
        factory: &mut dyn Factory,
    ) -> bool {
        self.draw_model_returning_output(id, width, height, world, opacity, renderer, factory)
            .is_some()
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_model_returning_output(
        &mut self,
        id: Model3dId,
        width: f32,
        height: f32,
        world: Mat2D,
        opacity: f32,
        renderer: &mut dyn Renderer,
        factory: &mut dyn Factory,
    ) -> Option<crate::shader::RenderedOreCanvas> {
        if width <= 0.0 || height <= 0.0 || opacity <= 0.0 {
            return None;
        }
        let aspect = (width / height).max(0.01);
        let plan = self.build_frame_plan(id, aspect)?;
        let aid = self
            .models
            .get(id.as_usize())
            .filter(|m| m.alive)
            .and_then(|m| m.asset_id)?;
        let asset = self.assets.get(&aid)?;

        let pr = self.pixel_ratio.clamp(0.5, 4.0);
        let pixel_w = ((width * pr).round() as u32).clamp(1, 4096);
        let pixel_h = ((height * pr).round() as u32).clamp(1, 4096);

        let mut prim_views: Vec<Model3dMeshPrimitiveData<'_>> =
            Vec::with_capacity(asset.baked_bytes.len() + 1);
        for b in asset.baked_bytes.iter() {
            prim_views.push(Model3dMeshPrimitiveData {
                vertex_bytes: &b.vertex_bytes,
                index_bytes: &b.index_bytes,
                index_count: b.index_count,
                deform: None,
            });
        }
        prim_views.push(Model3dMeshPrimitiveData {
            vertex_bytes: &asset.shadow_prim.vertex_bytes,
            index_bytes: &asset.shadow_prim.index_bytes,
            index_count: asset.shadow_prim.index_count,
            deform: None,
        });

        let map_wrap = |w: GlWrap| match w {
            GlWrap::Repeat => Model3dAddressMode::Repeat,
            GlWrap::MirroredRepeat => Model3dAddressMode::MirroredRepeat,
            GlWrap::ClampToEdge => Model3dAddressMode::ClampToEdge,
        };
        let map_filter = |f: GlFilter| match f {
            GlFilter::Nearest => Model3dFilterMode::Nearest,
            GlFilter::Linear => Model3dFilterMode::Linear,
        };
        let shadow_image_index = asset.baked.images.len();
        let mut image_views: Vec<Model3dImageData<'_>> =
            Vec::with_capacity(asset.baked.images.len() + 1);
        for img in &asset.baked.images {
            image_views.push(match img {
                Some(decoded) => Model3dImageData {
                    width: decoded.width,
                    height: decoded.height,
                    rgba_pixels: &decoded.pixels,
                },
                None => Model3dImageData {
                    width: 0,
                    height: 0,
                    rgba_pixels: &[],
                },
            });
        }
        image_views.push(Model3dImageData {
            width: asset.shadow_image.width,
            height: asset.shadow_image.height,
            rgba_pixels: &asset.shadow_image.pixels,
        });

        let mut texture_views: Vec<Model3dTextureData> =
            Vec::with_capacity(asset.model.textures.len() + 1);
        for tex in &asset.model.textures {
            texture_views.push(Model3dTextureData {
                image_index: tex.image,
                sampler: Model3dSamplerSpec {
                    wrap_u: map_wrap(tex.sampler.wrap_s),
                    wrap_v: map_wrap(tex.sampler.wrap_t),
                    min_filter: map_filter(tex.sampler.min_filter),
                    mag_filter: map_filter(tex.sampler.mag_filter),
                    mipmap_filter: tex.sampler.mipmap_filter.map(map_filter),
                },
            });
        }
        texture_views.push(Model3dTextureData {
            image_index: shadow_image_index,
            sampler: Model3dSamplerSpec {
                wrap_u: Model3dAddressMode::ClampToEdge,
                wrap_v: Model3dAddressMode::ClampToEdge,
                min_filter: Model3dFilterMode::Linear,
                mag_filter: Model3dFilterMode::Linear,
                mipmap_filter: Some(Model3dFilterMode::Linear),
            },
        });

        let draws: Vec<Model3dPassDraw<'_>> = plan
            .items
            .iter()
            .map(|item| Model3dPassDraw {
                primitive_index: item.mesh_index,
                ubo_bytes: &item.ubo_bytes,
                alpha_blend: item.alpha_blend,
                double_sided: item.double_sided,
                mirrored: item.mirrored,
                sort_depth: item.sort_depth,
                dynamic_vertex_bytes: item
                    .dynamic_vertex_slot
                    .and_then(|slot| plan.dynamic_vertex_streams.get(slot))
                    .map(Vec::as_slice),
                base_color_texture: item.base_color_texture,
                metallic_roughness_texture: item.metallic_roughness_texture,
                emissive_texture: item.emissive_texture,
                normal_texture: item.normal_texture,
                occlusion_texture: item.occlusion_texture,
            })
            .collect();

        let pass_params = Model3dPassParams {
            asset_id: aid,
            pbr_shader_rstb: pbr_shader_rstb(),
            primitives: &prim_views,
            images: &image_views,
            textures: &texture_views,
            draws: &draws,
            width: pixel_w,
            height: pixel_h,
        };

        let ore_begin = if self.flush_ore_before_draw {
            factory.canvas_content_host().and_then(|host| {
                let h = host.borrow();
                h.supports_interleaved_ore()
                    .then(|| h.begin_independent_ore())
                    .flatten()
            })
        } else {
            None
        };
        let entry_mut = self.models.get_mut(id.as_usize())?;
        let (rendered_canvas, err) = match self
            .gpu
            .execute_pass(factory, &mut entry_mut.surface, &pass_params)
        {
            Ok(canvas) => (canvas, None),
            Err(e) => (None, Some(e)),
        };

        if let Some(entry_mut) = self.models.get_mut(id.as_usize()) {
            entry_mut.dirty = false;
            entry_mut.draw_count = entry_mut.draw_count.saturating_add(1);
            entry_mut.last_error = err;
        }

        if let Some(canvas) = rendered_canvas {
            if self.flush_ore_before_draw
                && let Some(host) = factory.canvas_content_host()
                && host.borrow().supports_interleaved_ore()
            {
                host.borrow_mut().hoist_independent_ore(&canvas, ore_begin);
            }
            let scale_x = width / pixel_w as f32;
            let scale_y = height / pixel_h as f32;
            let xform = world * Mat2D::from_scale(scale_x, scale_y);
            renderer.save();
            renderer.transform(RenderMat2D(*xform.values()));
            let img = canvas.borrow().render_image();
            renderer.draw_image(
                Some(img.as_ref()),
                ImageSampler::LINEAR_CLAMP,
                BlendMode::SrcOver,
                opacity.clamp(0.0, 1.0),
            );
            renderer.restore();
            return Some(crate::shader::RenderedOreCanvas {
                canvas,
                active_width: pixel_w,
                active_height: pixel_h,
            });
        }
        None
    }
}
