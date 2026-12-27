//! Flat DOD procedural 3D scene table (`Scene3dTable`) for `<scene3d>` (`63100`).
//!
//! Built directly on `nuxie-model3d`, `nuxie-render-api::Scene3dGpuCache`, and
//! the safe pure-Rust `nuxie-luau-vm` — zero `mechanical_port`, zero Lua OOP GC
//! scene graphs, zero idle cost when static (`update`-only configurators or when
//! `advance` returns `false` with no playing clips or time-dependent materials).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use nux_kernels::math::mat2d::Mat2D;
use nux_kernels::math::vec2d::Vec2D;
use nux_model3d::bake::{
    BakedMesh, DecodedTextureImage, MAX_BAKED_INDICES, MAX_BAKED_VERTICES, PbrVertex,
    bake_primitive_deformed, contact_shadow_quad, contact_shadow_texture_rgba, skin_matrices,
};
use nux_model3d::math::{self as model_math, Matrix};
use nux_model3d::primitive::{
    MAX_PROCEDURAL_INDICES, MAX_PROCEDURAL_VERTICES, compute_mesh_bounds, pack_baked_mesh_bytes,
    recompute_mesh_normals,
};
use nux_model3d::quat::{self, Quat};
use nux_model3d::spatial;
use nux_model3d::{
    Bounds, Filter as GlFilter, Wrap as GlWrap, pose, scene3d_pbr_shader_rstb,
    scene3d_shadow_shader_rstb,
};
#[cfg(feature = "scripting-luau")]
use nux_render_api::ColorInt;
use nux_render_api::compact_hash_map::{
    CompactStringHashMap as SharedStringMap, CompactU64HashMap as SharedU64Map,
};
use nux_render_api::{
    BlendMode, CustomMaterialPrepareSpec, CustomMaterialVariantSpec, Factory, ImageSampler,
    MAX_SCENE3D_AGGREGATE_GPU_BYTES, MAX_SCENE3D_DRAWS_PER_FRAME, MAX_SCENE3D_TARGET_DIMENSION,
    Mat2D as RenderMat2D, Material3dFlags, Material3dPrewarmSpec, Model3dAddressMode, Model3dFilterMode,
    Model3dImageData, Model3dMeshPrimitiveData, Model3dSamplerSpec, Model3dTextureData,
    RenderImage, Renderer, SCENE3D_INSTANCE_STRIDE, SCENE3D_SHADOW_UBO_BYTE_SIZE,
    SCENE3D_UBO_BYTE_SIZE, Scene3dAssetUpload, Scene3dBlendMode, Scene3dGeometryRef,
    Scene3dGpuCache, Scene3dMaterialShader, Scene3dPassDraw, Scene3dPassParams,
    Scene3dSurfaceState, ShaderHookKind, ShaderHookTextureBinding, ShaderUniformValue,
    SharedModel3dAssetCache, WeakOreContextHandle, estimate_scene3d_resident_target_bytes,
    material3d_artifact_supports_instancing, resolve_prewarm_ore,
};

use crate::haptic::{ScriptHapticRequest, push_coalesced_script_haptic};
use crate::compact_map::{
    CompactFastU64HashSet, CompactFastU64U32Map, CompactKeyHashMap, CompactStringHashMap,
    CompactStringU32Map, CompactU64HashMap, CompactU64HashSet,
};
use crate::id::{BoxId, NodeIdx, ObjectRef, Scene3dId, VideoId};
use crate::layout::LayoutTable;
use crate::model3d::{
    Model3dEnvironmentPreset, Model3dTable, Model3dToneMapping, RegisteredModel3dAsset,
};
use crate::nxcb::BorrowedValue;
use crate::script::{
    DEFAULT_SCRIPT_STEP_BUDGET, PROP_COMPONENT_NAME, PROP_CUSTOM_BOOL_VALUE,
    PROP_CUSTOM_COLOR_VALUE, PROP_CUSTOM_NUMBER_VALUE, PROP_CUSTOM_STRING_VALUE,
    PROP_CUSTOM_TRIGGER_VALUE, PROP_SCRIPT_INPUT_ARTBOARD_ID, PROP_SCRIPT_INPUT_IMAGE_ASSET_ID,
    PROP_SCRIPT_INPUT_MATERIAL3D_ASSET_ID, PROP_SCRIPT_INPUT_MODEL3D_ASSET_ID,
    PROP_SCRIPT_INPUT_VIDEO_ASSET_ID, ScriptAssetRef, ScriptError, ScriptInputValue,
    ScriptPointerDispatch, ScriptPointerPhase,
};
use crate::shader::{RegisteredShaderAsset, ShaderTable};
use crate::transform::TransformTable;
use crate::tree::{NodeFlags, NodeKind, TreeTable};
use crate::video::VideoTable;

#[cfg(feature = "scripting-luau")]
#[path = "scene3d_luau.rs"]
mod luau_bindings;

pub const TYPE_SCENE3D: u16 = 63100;
pub const TYPE_SCENE3D_EVENT_SLOT: u16 = 63101;

pub const PROP_SCENE3D_SCRIPT_ASSET_ID: u16 = 63100;
pub const PROP_SCENE3D_PAUSED: u16 = 63101;
pub const PROP_SCENE3D_TIME_SCALE: u16 = 63102;
pub const PROP_SCENE3D_ENVIRONMENT_PRESET: u16 = 63103;
pub const PROP_SCENE3D_EXPOSURE: u16 = 63104;
pub const PROP_SCENE3D_TONE_MAPPING: u16 = 63105;
pub const PROP_SCENE3D_SHADOW_MODE: u16 = 63106;
pub const PROP_SCENE3D_RESOLUTION_SCALE: u16 = 63107;
pub const PROP_SCENE3D_REDUCE_MOTION_POLICY: u16 = 63108;
pub const PROP_SCENE3D_EVENT_PAYLOAD_KIND: u16 = 63110;

/// Spec §6 hard caps.
pub const MAX_SCENE3D_ENTITIES: usize = 1_024;
pub const MAX_SCENE3D_TOTAL_INSTANCES: usize = 16_384;
pub const MAX_SCENE3D_TOTAL_PROCEDURAL_VERTS: usize = 256_000;
pub const MAX_SCENE3D_TOTAL_PROCEDURAL_INDICES: usize = 768_000;
pub const MAX_SCENE3D_PROCEDURAL_MESHES: usize = 1_024;
pub const MAX_SCENE3D_DYNAMIC_LIGHTS: usize = 4;
pub const MAX_SCENE3D_MATERIALS: usize = 128;
pub const MAX_SCENE3D_EMITS_PER_CALLBACK: usize = 16;
pub const MAX_SCENE3D_RAYCAST_ALL_HITS: usize = 16;
pub const MAX_SCENE3D_ENTITY_TAG_BYTES: usize = 256;
/// Maximum aggregate CPU bytes retained across active interrupted-crossfade pose
/// snapshots in one [`Scene3dWorld`] (prevents many entities on large rigs from
/// retaining unbounded memory outside the Luau heap).
pub const MAX_SCENE3D_CROSSFADE_SNAPSHOT_BYTES: usize = 8 * 1024 * 1024;
/// Maximum animated vertices deformed per spatial query (`raycast_all`, `overlap_sphere`,
/// `overlap_aabb`) before falling back to O(1) precomputed primitive rest bounds.
pub const MAX_SCENE3D_SPATIAL_QUERY_DEFORM_VERTICES: usize = 65_536;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum SpatialCrossfadeFromKey {
    Rest,
    Clip(Option<usize>, u32),
    Snapshot(u64),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct SpatialCrossfadeKey {
    from: SpatialCrossfadeFromKey,
    alpha_bits: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct SpatialPoseCacheKey {
    asset_id: u32,
    normalize: bool,
    clip_index: Option<usize>,
    time_bits: u32,
    crossfade: Option<SpatialCrossfadeKey>,
    bone_overrides: Vec<(usize, [u32; 4], u8, u32)>,
    morph_overrides: Vec<(Option<usize>, String, u32)>,
    fallback_draws: Vec<usize>,
}
pub const MAX_SCENE3D_OVERLAP_RESULTS: usize = 64;
pub const MAX_SCENE3D_MESH_COLLIDER_TRIANGLES: usize = 4_096;
pub const MAX_SCENE3D_AUDIO_CMDS_PER_CALLBACK: usize = 16;
/// Bound for pending outbound queues so advance-only callers cannot accumulate unbounded outputs.
pub(crate) const MAX_PENDING_SCENE3D_EVENTS: usize = 256;
const MAX_PENDING_SCENE3D_AUDIO: usize = 256;
/// Bound for deferred triggers queued while a Scene3D node is asleep or collapsed.
const MAX_PENDING_SCENE3D_TRIGGERS: usize = 64;

enum CachedRayMeshDraw {
    Rest {
        mesh_index: usize,
        local_xform: Matrix,
    },
    Deformed {
        positions: Vec<[f32; 3]>,
        indices: Vec<u32>,
        local_xform: Matrix,
    },
}
/// Byte caps on outbound Scene3D event names/payloads and audio paths so controllers
/// cannot allocate unbounded strings outside the Luau heap or blow past the player result cap.
const MAX_SCENE3D_EVENT_NAME_BYTES: usize = 256;
const MAX_SCENE3D_EVENT_PAYLOAD_BYTES: usize = 16 * 1024;
const MAX_SCENE3D_AUDIO_PATH_BYTES: usize = 1024;
pub(crate) const MAX_SCENE3D_PENDING_EVENT_BYTES: usize = 256 * 1024;
const MAX_SCENE3D_PENDING_AUDIO_BYTES: usize = 64 * 1024;
/// Reserved procedural mesh ID for the shared unit ground contact-shadow quad.
const CONTACT_SHADOW_MESH_ID: u64 = u64::MAX;

#[inline]
fn script_event_payload_bytes(payload: &ScriptEventPayload) -> usize {
    match payload {
        ScriptEventPayload::None => 0,
        ScriptEventPayload::Number(_) => 8,
        ScriptEventPayload::Bool(_) => 1,
        ScriptEventPayload::String(s) => s.len(),
    }
}

#[inline]
pub(crate) fn script_event_bytes(name: &str, payload: &ScriptEventPayload) -> usize {
    name.len()
        .saturating_add(script_event_payload_bytes(payload))
}

#[inline]
fn audio_cmd_bytes(cmd: &Scene3dAudioCommand) -> usize {
    cmd.path.len().saturating_add(32)
}

/// Static structural summary of an enveloped Luau script module, computed with
/// zero Luau VM heap allocation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Scene3dScriptModuleSummary {
    /// True iff the module's main proto unconditionally constructs and returns
    /// a zero-upvalue closure with no module-scope calls or global reads.
    pub main_returns_pure_closure: bool,
    /// True iff any proto in the module reads Scene3D-exclusive globals
    /// (`Quat` or `Mesh3D`).
    pub references_scene3d_globals: bool,
    /// True iff the top-level main proto unconditionally indexes a
    /// Scene3D-exclusive global (`Quat` or `Mesh3D`) before any branch or call.
    pub main_requires_scene3d_at_load: bool,
    /// True iff the main proto constructs a table (`NEWTABLE`/`DUPTABLE`) and
    /// does not exclusively return a closure at its `RETURN` sites.
    pub main_may_return_table: bool,
    /// Conservative upper bound on `Vm::load` heap bytes for the bytecode itself
    /// (excluding the interned chunk name).
    pub estimated_load_heap_bytes: usize,
    /// True iff any constant requires live VM environment lookup during load.
    pub has_env_dependent_constants: bool,
    /// True iff static validation proves the chunk (for an empty chunk name)
    /// fits within the hardened VM heap budget without environment-dependent
    /// import table keys.
    pub fits_hardened_vm_zero_boot: bool,
}

impl Scene3dScriptModuleSummary {
    /// Returns `true` iff this validated module together with `chunk_name` fits
    /// within the hardened VM zero-boot load-heap ceiling.
    pub fn fits_hardened_vm_zero_boot_for_name(&self, chunk_name: &str) -> bool {
        #[cfg(feature = "scripting-luau")]
        {
            !self.has_env_dependent_constants
                && luau_bindings::load_heap_fits_hardened_vm_zero_boot(
                    self.estimated_load_heap_bytes,
                    chunk_name.len(),
                )
        }
        #[cfg(not(feature = "scripting-luau"))]
        {
            let _ = chunk_name;
            false
        }
    }
}

/// Shadow mode on `<scene3d>`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Scene3dShadowMode {
    #[default]
    None = 0,
    Contact = 1,
    Directional = 2,
}

impl Scene3dShadowMode {
    pub fn from_u32(v: u32) -> Self {
        match v {
            1 => Self::Contact,
            2 => Self::Directional,
            _ => Self::None,
        }
    }
}

/// Reduced-motion policy on `<scene3d>`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Scene3dReduceMotionPolicy {
    #[default]
    Notify = 0,
    Pause = 1,
}

impl Scene3dReduceMotionPolicy {
    pub fn from_u32(v: u32) -> Self {
        match v {
            1 => Self::Pause,
            _ => Self::Notify,
        }
    }
}

/// Typed outbound payload emitted via `scene:emit(name, payload?)`.
#[derive(Clone, Debug, PartialEq)]
pub enum ScriptEventPayload {
    None,
    Number(f64),
    Bool(bool),
    String(String),
}

/// One outbound script event drained during [`crate::Scene::step`].
#[derive(Clone, Debug, PartialEq)]
pub struct ScriptEventReport {
    pub node: NodeIdx,
    pub object: Option<ObjectRef>,
    pub name: String,
    pub payload: ScriptEventPayload,
}

/// Audio playback request queued by a `<scene3d>` script (`clip:play(...)` / `clip:stop()`).
#[derive(Clone, Debug, PartialEq)]
pub struct Scene3dAudioCommand {
    pub node: NodeIdx,
    /// Stable monotonic audio owner identifier for the emitting `<scene3d>` controller,
    /// allowing hosts to disambiguate identical clip paths across multiple scenes and
    /// match teardown/replacement stop commands to the exact prior instance.
    pub owner_id: u64,
    pub path: String,
    pub stop: bool,
    pub volume: f32,
    pub pitch: f32,
    pub looping: bool,
}

/// Generational handle referencing one entity inside [`Scene3dWorld`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Entity3dHandle {
    pub slot: u32,
    pub generation: u32,
}

/// Generational handle referencing a procedural mesh inside [`Scene3dWorld`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Mesh3dHandle {
    pub slot: u32,
    pub generation: u32,
}

/// Generational handle referencing an `InstanceBatch3D` inside [`Scene3dWorld`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Batch3dHandle {
    pub slot: u32,
    pub generation: u32,
}

/// Generational handle referencing a `Material3D` instance inside [`Scene3dWorld`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Material3dHandle {
    pub slot: u32,
    pub generation: u32,
}

/// Generational handle referencing a `Light3D` inside [`Scene3dWorld`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Light3dHandle {
    pub slot: u32,
    pub generation: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColliderKind {
    None,
    #[default]
    Aabb,
    Sphere,
    Mesh,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntityGeometrySource {
    Empty,
    Model { asset_id: u32, normalize: bool },
    Mesh(Mesh3dHandle),
}

/// Easing curve applied to skeletal clip crossfade progress `u in [0, 1]`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CrossfadeEasing {
    #[default]
    Smoothstep,
    Linear,
    EaseIn,
    EaseOut,
}

impl CrossfadeEasing {
    #[inline]
    pub fn evaluate(self, u: f32) -> f32 {
        let t = if u.is_finite() {
            u.clamp(0.0, 1.0)
        } else {
            1.0
        };
        match self {
            Self::Linear => t,
            Self::Smoothstep => t * t * (3.0 - 2.0 * t),
            Self::EaseIn => t * t,
            Self::EaseOut => 1.0 - (1.0 - t) * (1.0 - t),
        }
    }

    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s {
            "linear" => Some(Self::Linear),
            "smoothstep" | "easeInOut" | "ease-in-out" => Some(Self::Smoothstep),
            "easeIn" | "ease-in" => Some(Self::EaseIn),
            "easeOut" | "ease-out" => Some(Self::EaseOut),
            _ => None,
        }
    }
}

/// Owned clip selector retained across model hot-reloads so named and numeric
/// clip selections preserve their exact resolution semantics without conflating
/// out-of-range numeric indices with the empty-string default clip selector.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OwnedClipSelector {
    Name(String),
    Index(usize),
}

impl OwnedClipSelector {
    pub fn resolve(&self, model: &nux_model3d::Model) -> Option<usize> {
        match self {
            Self::Name(name) => resolve_model_clip_index(model, name),
            Self::Index(idx) => (*idx < model.animations.len()).then_some(*idx),
        }
    }
}

/// Source pose for an active clip-to-clip crossfade.
#[derive(Clone, Debug)]
pub enum CrossfadeFrom {
    /// Blending from the model's rest pose.
    Rest,
    /// Blending from a previously selected clip (advancing while `playing`).
    Clip {
        clip_selector: Option<OwnedClipSelector>,
        clip_index: Option<usize>,
        time: f32,
        speed: f32,
        looping: bool,
        playing: bool,
    },
    /// Blending from a frozen pre-override TRS + morph snapshot captured when
    /// interrupting an already-active crossfade mid-flight.
    Snapshot {
        snapshot_id: u64,
        pose: nux_model3d::SampledPose,
        bytes: usize,
    },
}

fn estimate_model_snapshot_bytes(model: &nux_model3d::Model) -> usize {
    let node_count = model.nodes.len();
    let parts_bytes = node_count.saturating_mul(std::mem::size_of::<Option<nux_model3d::NodeTrs>>());
    let weights_outer = node_count.saturating_mul(std::mem::size_of::<Vec<f32>>());
    let mut weights_inner = 0usize;
    for node in &model.nodes {
        if let Some(mesh) = node.mesh.and_then(|mi| model.meshes.get(mi)) {
            weights_inner = weights_inner.saturating_add(
                mesh.morph_target_count
                    .saturating_mul(std::mem::size_of::<f32>()),
            );
        }
    }
    parts_bytes
        .saturating_add(weights_outer)
        .saturating_add(weights_inner)
}

fn sampled_pose_bytes(pose: &nux_model3d::SampledPose) -> usize {
    let parts_bytes = pose
        .parts
        .len()
        .saturating_mul(std::mem::size_of::<Option<nux_model3d::NodeTrs>>());
    let weights_outer = pose
        .weights
        .len()
        .saturating_mul(std::mem::size_of::<Vec<f32>>());
    let mut weights_inner = 0usize;
    for w in &pose.weights {
        weights_inner =
            weights_inner.saturating_add(w.len().saturating_mul(std::mem::size_of::<f32>()));
    }
    parts_bytes
        .saturating_add(weights_outer)
        .saturating_add(weights_inner)
}

/// Active skeletal clip crossfade state on an entity.
#[derive(Clone, Debug)]
pub struct CrossfadeState {
    pub from: CrossfadeFrom,
    pub elapsed: f32,
    pub duration: f32,
    pub easing: CrossfadeEasing,
    pub paused: bool,
}

impl CrossfadeState {
    #[inline]
    pub fn alpha(&self) -> f32 {
        if !self.duration.is_finite() || self.duration <= 0.0 {
            return 1.0;
        }
        let u = if self.elapsed.is_finite() {
            (self.elapsed / self.duration).clamp(0.0, 1.0)
        } else {
            1.0
        };
        self.easing.evaluate(u)
    }
}

/// Owned bone selector retained across model hot-reloads so both named and
/// indexed bone overrides (including unnamed or duplicate-named joints) rebind cleanly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OwnedBoneSelector {
    Name(String),
    Index(usize),
}

impl OwnedBoneSelector {
    pub fn resolve(&self, model: &nux_model3d::Model) -> Option<usize> {
        match self {
            Self::Name(name) => model.find_bone_node_by_name(name),
            Self::Index(idx) => model.joint_node_at(*idx),
        }
    }
}

/// Preserved bone override entry for GLB hot-reload rebinding.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedBoneOverride {
    pub selector: OwnedBoneSelector,
    /// Cached resolved node index on the currently loaded model so alias removal
    /// compares integers in O(1) per entry without re-scanning the skeleton.
    pub resolved_node: Option<usize>,
    pub rotation: Quat,
    pub mode: nux_model3d::BoneOverrideMode,
    pub weight: f32,
}

/// Selector for `Scene3dWorld::crossfade_clip`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipSelector<'a> {
    Name(&'a str),
    Index(usize),
}

/// Options for `Scene3dWorld::crossfade_clip`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CrossfadeClipOptions {
    pub looping: bool,
    pub speed: f32,
    pub start_time: f32,
    pub easing: CrossfadeEasing,
}

impl Default for CrossfadeClipOptions {
    fn default() -> Self {
        Self {
            looping: true,
            speed: 1.0,
            start_time: 0.0,
            easing: CrossfadeEasing::Smoothstep,
        }
    }
}

/// Bone identifier accepted by `setBoneRotation`, `setBoneEuler`,
/// `clearBoneOverride`, `boneWorldPosition`, and `boneWorldRotation`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoneQuery<'a> {
    Name(&'a str),
    Index(usize),
}

/// Target selector accepted by `Scene3dWorld::clear_morph_weight`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MorphClearTarget<'a> {
    Index(usize),
    Name(&'a str),
}

#[derive(Clone, Debug, Default)]
pub struct EntityAnimState {
    /// `None` when no clip was ever selected (rest pose + manual bone/morph overrides).
    /// `Some(OwnedClipSelector::Name(""))` when the default clip was explicitly requested.
    /// `Some(OwnedClipSelector::Name(name))` / `Some(OwnedClipSelector::Index(idx))` otherwise.
    pub clip_selector: Option<OwnedClipSelector>,
    pub clip_index: Option<usize>,
    pub time: f32,
    pub speed: f32,
    pub looping: bool,
    pub playing: bool,
    pub crossfade: Option<CrossfadeState>,
    pub bone_overrides: Vec<nux_model3d::BoneRotationOverride>,
    /// Preserves named and indexed bone overrides so GLB hot-reloads rebind safely.
    pub saved_bone_overrides: Vec<SavedBoneOverride>,
    pub morph_overrides: Vec<nux_model3d::MorphWeightOverride>,
}

/// Evaluates the entity's pre-override clip (or active crossfade) pose.
pub(crate) fn evaluate_entity_clip_pose(
    model: &nux_model3d::Model,
    anim: &EntityAnimState,
) -> nux_model3d::SampledPose {
    let to_pose = pose::sample_pose(model, anim.clip_index, anim.time);
    let Some(ref cf) = anim.crossfade else {
        return to_pose;
    };
    let alpha = cf.alpha();
    if alpha >= 1.0 {
        return to_pose;
    }
    match &cf.from {
        CrossfadeFrom::Rest => {
            let from_pose = pose::sample_pose(model, None, 0.0);
            pose::blend_sampled(&from_pose, &to_pose, alpha)
        }
        CrossfadeFrom::Clip {
            clip_index, time, ..
        } => {
            let from_pose = pose::sample_pose(model, *clip_index, *time);
            pose::blend_sampled(&from_pose, &to_pose, alpha)
        }
        CrossfadeFrom::Snapshot { pose: snap, .. } => pose::blend_sampled(snap, &to_pose, alpha),
    }
}

/// Evaluates the entity's full final pose (clip/crossfade + bone & morph overrides).
pub(crate) fn evaluate_entity_pose(
    model: &nux_model3d::Model,
    anim: &EntityAnimState,
) -> pose::Pose {
    let sampled = evaluate_entity_clip_pose(model, anim);
    pose::apply_overrides_and_finalize(model, sampled, &anim.bone_overrides, &anim.morph_overrides)
}

/// Evaluates only local 4x4 node matrices for the entity (skipping morph channels).
fn evaluate_entity_pose_locals(
    model: &nux_model3d::Model,
    anim: &EntityAnimState,
) -> Vec<Matrix> {
    let to_pose = pose::sample_pose_transforms(model, anim.clip_index, anim.time);
    let sampled = match anim.crossfade.as_ref() {
        Some(cf) if cf.alpha() < 1.0 => {
            let alpha = cf.alpha();
            match &cf.from {
                CrossfadeFrom::Rest => {
                    let from_pose = pose::sample_pose_transforms(model, None, 0.0);
                    pose::blend_sampled(&from_pose, &to_pose, alpha)
                }
                CrossfadeFrom::Clip {
                    clip_index, time, ..
                } => {
                    let from_pose = pose::sample_pose_transforms(model, *clip_index, *time);
                    pose::blend_sampled(&from_pose, &to_pose, alpha)
                }
                CrossfadeFrom::Snapshot { pose: snap, .. } => {
                    pose::blend_sampled(snap, &to_pose, alpha)
                }
            }
        }
        _ => to_pose,
    };
    pose::apply_bone_overrides_to_locals(model, sampled, &anim.bone_overrides)
}

fn advance_clip_clock(
    time: &mut f32,
    playing: &mut bool,
    speed: f32,
    looping: bool,
    duration: f32,
    dt: f32,
) -> bool {
    if duration > 1e-6 {
        *time += dt * speed;
        if looping {
            *time = time.rem_euclid(duration);
        } else if speed > 0.0 && *time >= duration {
            *time = duration;
            *playing = false;
        } else if speed < 0.0 && *time <= 0.0 {
            *time = 0.0;
            *playing = false;
        }
        true
    } else {
        *time = 0.0;
        *playing = false;
        false
    }
}

/// Single source of truth for resolving `<scene3d>` logical dimensions across
/// initialization/resize (`Scene::scene3d_node_size`), rendering (`DrawOrder`),
/// and pointer hit testing (`InputTable`).
pub(crate) fn resolve_scene3d_dimensions(
    tree: &TreeTable,
    layout: &LayoutTable,
    transforms: &TransformTable,
    node: NodeIdx,
) -> (f32, f32) {
    let leaf = layout.leaf_solved_rect(node);
    if leaf.width > 0.0 || leaf.height > 0.0 {
        return (leaf.width, leaf.height);
    }
    let ni = node.as_usize();
    let tw = transforms.width.get(ni).copied().unwrap_or(0.0);
    let th = transforms.height.get(ni).copied().unwrap_or(0.0);
    if tw > 0.0 || th > 0.0 {
        return (tw, th);
    }
    let mut anc = tree.parent(node);
    while anc.is_some() {
        if anc == NodeIdx::ROOT {
            let rw = transforms
                .width
                .get(NodeIdx::ROOT.as_usize())
                .copied()
                .unwrap_or(0.0);
            let rh = transforms
                .height
                .get(NodeIdx::ROOT.as_usize())
                .copied()
                .unwrap_or(0.0);
            return (rw, rh);
        }
        if tree.kind(anc) == NodeKind::Box {
            let pr = layout.solved_rect(BoxId(tree.payload(anc)));
            if pr.width > 0.0 || pr.height > 0.0 {
                return (pr.width, pr.height);
            }
            let pw = transforms.width.get(anc.as_usize()).copied().unwrap_or(0.0);
            let ph = transforms
                .height
                .get(anc.as_usize())
                .copied()
                .unwrap_or(0.0);
            return (pw, ph);
        }
        let aw = transforms.width.get(anc.as_usize()).copied().unwrap_or(0.0);
        let ah = transforms
            .height
            .get(anc.as_usize())
            .copied()
            .unwrap_or(0.0);
        if aw > 0.0 || ah > 0.0 {
            return (aw, ah);
        }
        anc = tree.parent(anc);
    }
    (0.0, 0.0)
}

/// Resolves a glTF animation clip identifier consistently across `ModelAsset3D.clips()`,
/// `Entity3D.playClip()`, `Entity3D.clipDuration()`, and `sync_model_asset` reloads.
/// Empty strings select clip 0; named clips match first by authored name, and synthetic
/// `"clip_<idx>"` labels match unnamed animations at `<idx>`.
pub(crate) fn resolve_model_clip_index(
    model: &nux_model3d::Model,
    clip_name: &str,
) -> Option<usize> {
    if clip_name.is_empty() {
        return (!model.animations.is_empty()).then_some(0);
    }
    if let Some(pos) = model
        .animations
        .iter()
        .position(|c| c.name.as_deref() == Some(clip_name))
    {
        return Some(pos);
    }
    clip_name
        .strip_prefix("clip_")
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|&idx| model.animations.get(idx).is_some_and(|c| c.name.is_none()))
}

#[derive(Clone, Debug)]
pub struct ProceduralMeshEntry {
    pub generation: u32,
    pub alive: bool,
    pub gpu_mesh_id: u64,
    /// True once `draw_scene3d` has submitted this mesh to `Scene3dGpuCache`, so
    /// non-rendered scenes never queue unused GPU evictions on destroy.
    pub gpu_uploaded: bool,
    pub revision: u64,
    pub mesh: BakedMesh,
    pub bounds: Bounds,
    pub vertex_bytes: Vec<u8>,
    pub index_bytes: Vec<u8>,
    pub dynamic: bool,
}

#[derive(Clone, Debug)]
pub struct InstanceBatchEntry {
    pub generation: u32,
    pub alive: bool,
    pub visible: bool,
    pub cast_shadow: bool,
    pub source: EntityGeometrySource,
    pub material: Option<Material3dHandle>,
    pub max_count: usize,
    pub active_count: usize,
    /// Tightly packed 80-byte (`20 f32`) `InstanceData` records:
    /// `[row0(4), row1(4), row2(4), color(4), custom(4)]`.
    pub data: Vec<u8>,
    pub dirty: bool,
    /// Stable monotonic GPU cache key minted on batch creation.
    pub gpu_batch_id: u64,
    /// Tracks whether this batch currently has a live GPU vertex buffer on the surface.
    pub gpu_uploaded: bool,
    /// Monotonic revision bumped on every mutation to `data` or `active_count`.
    pub revision: u64,
}

impl InstanceBatchEntry {
    #[inline]
    pub fn mark_mutated(&mut self) {
        self.dirty = true;
        self.revision = self.revision.wrapping_add(1).max(1);
    }
    fn new_identity_bytes(max_count: usize) -> Vec<u8> {
        let stride = SCENE3D_INSTANCE_STRIDE as usize;
        let mut data = vec![0u8; max_count * stride];
        let one = 1.0f32.to_le_bytes();
        for i in 0..max_count {
            let base = i * stride;
            // Identity 3x4 affine rows
            data[base..base + 4].copy_from_slice(&one); // m00
            data[base + 20..base + 24].copy_from_slice(&one); // m11
            data[base + 40..base + 44].copy_from_slice(&one); // m22
            // White tint RGBA = (1, 1, 1, 1)
            data[base + 48..base + 52].copy_from_slice(&one);
            data[base + 52..base + 56].copy_from_slice(&one);
            data[base + 56..base + 60].copy_from_slice(&one);
            data[base + 60..base + 64].copy_from_slice(&one);
        }
        data
    }

    pub fn write_matrix(&mut self, index: usize, m: &Matrix) -> Result<(), String> {
        if index >= self.max_count {
            return Err(format!(
                "instance index {index} out of bounds (maxCount = {})",
                self.max_count
            ));
        }
        if !m.iter().all(|v| v.is_finite()) {
            return Err("instance matrix contains non-finite values".to_owned());
        }
        let base = index * (SCENE3D_INSTANCE_STRIDE as usize);
        // Column-major `m` -> 3 affine rows `[m00, m01, m02, tx]`, `[m10, m11, m12, ty]`, `[m20, m21, m22, tz]`
        let rows: [f32; 12] = [
            m[0], m[4], m[8], m[12], // row 0
            m[1], m[5], m[9], m[13], // row 1
            m[2], m[6], m[10], m[14], // row 2
        ];
        for (j, f) in rows.iter().enumerate() {
            let off = base + j * 4;
            self.data[off..off + 4].copy_from_slice(&f.to_le_bytes());
        }
        self.mark_mutated();
        Ok(())
    }

    pub fn write_color(&mut self, index: usize, rgba: [f32; 4]) -> Result<(), String> {
        if index >= self.max_count {
            return Err(format!(
                "instance index {index} out of bounds (maxCount = {})",
                self.max_count
            ));
        }
        if !rgba.iter().all(|v| v.is_finite()) {
            return Err("instance color contains non-finite values".to_owned());
        }
        let base = index * (SCENE3D_INSTANCE_STRIDE as usize) + 48;
        for (j, f) in rgba.iter().enumerate() {
            let off = base + j * 4;
            self.data[off..off + 4].copy_from_slice(&f.to_le_bytes());
        }
        self.mark_mutated();
        Ok(())
    }

    pub fn write_custom(&mut self, index: usize, custom: [f32; 4]) -> Result<(), String> {
        if index >= self.max_count {
            return Err(format!(
                "instance index {index} out of bounds (maxCount = {})",
                self.max_count
            ));
        }
        if !custom.iter().all(|v| v.is_finite()) {
            return Err("instance custom vec4 contains non-finite values".to_owned());
        }
        let base = index * (SCENE3D_INSTANCE_STRIDE as usize) + 64;
        for (j, f) in custom.iter().enumerate() {
            let off = base + j * 4;
            self.data[off..off + 4].copy_from_slice(&f.to_le_bytes());
        }
        self.mark_mutated();
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct MaterialInstanceEntry {
    pub generation: u32,
    pub alive: bool,
    pub shader_asset_id: u32,
    pub shader_ref: ScriptAssetRef,
    pub uniform_values: SharedStringMap<ShaderUniformValue>,
    pub ubo_bytes: Vec<u8>,
    pub alpha_mode_override: Option<u8>,
    pub double_sided_override: Option<bool>,
    /// User Group 1 texture bindings: `binding_slot -> (slot_name, image_asset_ref)`.
    pub image_bindings: SharedU64Map<u8, (String, ScriptAssetRef)>,
    /// User Group 1 live video bindings: `binding_slot -> (slot_name, VideoId)`.
    pub video_bindings: SharedU64Map<u8, (String, VideoId)>,
    /// Reflected NXIF v3 `Material3D` defaults (`alpha_mode`, `double_sided`, `unlit`, etc.).
    pub shader_flags: Material3dFlags,
    pub uses_time: bool,
    /// Whether the underlying shader artifact defines `vs_main_instanced` (otherwise
    /// instanced batches fall back to the static built-in PBR pipeline).
    pub supports_instancing: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Light3dKind {
    Off = 0,
    Directional = 1,
    Point = 2,
    Spot = 3,
}

#[derive(Clone, Debug)]
pub struct Light3dEntry {
    pub generation: u32,
    pub alive: bool,
    pub enabled: bool,
    pub kind: Light3dKind,
    pub position: [f32; 3],
    pub direction: [f32; 3],
    pub color: [f32; 3],
    pub intensity: f32,
    pub range: f32,
    pub inner_angle_deg: f32,
    pub outer_angle_deg: f32,
    pub cast_shadow: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CameraProjection {
    Perspective { fov_deg: f32, near: f32, far: f32 },
    Ortho { height: f32, near: f32, far: f32 },
}

#[derive(Clone, Copy, Debug)]
pub struct Camera3dState {
    pub projection: CameraProjection,
    pub position: [f32; 3],
    pub rotation: Quat,
}

impl Default for Camera3dState {
    fn default() -> Self {
        Self {
            projection: CameraProjection::Perspective {
                fov_deg: 40.0,
                near: 0.05,
                far: 200.0,
            },
            position: [0.0, 1.5, 4.0],
            rotation: quat::look_rotation([0.0, -1.5, -4.0], [0.0, 1.0, 0.0]),
        }
    }
}

impl Camera3dState {
    pub fn view_matrix(&self) -> Matrix {
        let forward = quat::rotate_vec(self.rotation, [0.0, 0.0, -1.0]);
        let up = quat::rotate_vec(self.rotation, [0.0, 1.0, 0.0]);
        let target = [
            self.position[0] + forward[0],
            self.position[1] + forward[1],
            self.position[2] + forward[2],
        ];
        spatial::look_at_matrix(self.position, target, up)
    }

    pub fn proj_matrix(&self, aspect: f32) -> Matrix {
        let aspect = if aspect.is_finite() && aspect > 1e-4 {
            aspect
        } else {
            1.0
        };
        match self.projection {
            CameraProjection::Perspective { fov_deg, near, far } => spatial::perspective_matrix(
                fov_deg.clamp(1.0, 175.0).to_radians(),
                aspect,
                near,
                far,
            ),
            CameraProjection::Ortho { height, near, far } => {
                let half_h = (height.max(1e-3)) * 0.5;
                let half_w = half_h * aspect;
                spatial::ortho_matrix(half_w, half_h, near, far)
            }
        }
    }

    pub fn view_proj(&self, aspect: f32) -> Matrix {
        let v = self.view_matrix();
        let p = self.proj_matrix(aspect);
        model_math::multiply(&p, &v)
    }
}

/// Result of a Rust-native `scene:raycast(...)` query.
#[derive(Clone, Debug, PartialEq)]
pub struct RaycastHit {
    pub entity: Entity3dHandle,
    pub point: [f32; 3],
    pub normal: [f32; 3],
    pub distance: f32,
    pub tag: String,
}

type PrimMorphBounds = ([f32; 3], [f32; 3], Vec<([f32; 3], [f32; 3])>);

/// Shared asset snapshot passed into [`Scene3dWorld`] so Luau callbacks can
/// resolve `.glb` models, `.wgsl` `Material3D` shaders, images, and videos
/// with zero `RefCell` cycles on the parent `Scene`.
#[derive(Default)]
pub struct Scene3dAssetRegistry {
    pub models_by_id: SharedU64Map<u32, RegisteredModel3dAsset>,
    /// Precomputed local-space AABB per baked primitive (`asset.baked.meshes[i]`),
    /// computed once on model registration so animated shadow bounds stay O(1) per draw.
    pub model_prim_bounds: SharedU64Map<u32, Vec<([f32; 3], [f32; 3])>>,
    /// Precomputed unmorphed base AABB plus per-target position-delta `(min, max)`
    /// per baked primitive (`asset.baked.meshes[i]`) for O(targets) conservative bounds
    /// when a morphed primitive exceeds the spatial-query deformation vertex budget.
    pub model_prim_morph_bounds: SharedU64Map<u32, Vec<Option<PrimMorphBounds>>>,
    pub model_names: HashMap<String, u32>,
    pub shaders_by_id: SharedU64Map<u32, RegisteredShaderAsset>,
    pub shader_names: HashMap<String, u32>,
    pub images: SharedStringMap<Rc<dyn RenderImage>>,
    pub images_by_id: SharedU64Map<u32, Rc<dyn RenderImage>>,
    /// Tracks which numeric image `asset_id` currently owns each alias in `images`
    /// so renaming an asset ID removes superseded aliases in O(1).
    pub image_names: HashMap<String, u32>,
    pub image_id_to_name: SharedU64Map<u32, String>,
}

impl Scene3dAssetRegistry {
    pub fn resolve_model(&self, asset_ref: &ScriptAssetRef) -> Option<u32> {
        match asset_ref {
            ScriptAssetRef::Id(id) => self.models_by_id.contains_key(id).then_some(*id),
            ScriptAssetRef::Name(name) => self.model_names.get(name).copied(),
        }
    }

    pub fn resolve_shader(&self, asset_ref: &ScriptAssetRef) -> Option<u32> {
        match asset_ref {
            ScriptAssetRef::Id(id) => self.shaders_by_id.contains_key(id).then_some(*id),
            ScriptAssetRef::Name(name) => self.shader_names.get(name).copied(),
        }
    }

    pub fn resolve_material3d_shader(&self, asset_ref: &ScriptAssetRef) -> Option<u32> {
        let aid = self.resolve_shader(asset_ref)?;
        self.shaders_by_id
            .get(&aid)
            .filter(|s| s.interface.hook_kind == ShaderHookKind::Material3d)
            .map(|_| aid)
    }

    pub fn resolve_image(&self, asset_ref: &ScriptAssetRef) -> Option<&Rc<dyn RenderImage>> {
        match asset_ref {
            ScriptAssetRef::Id(id) => self.images_by_id.get(id),
            ScriptAssetRef::Name(name) => self.images.get(name),
        }
    }
}

/// Flat SoA 3D world owned by one `<scene3d>` entry.
pub struct Scene3dWorld {
    // Entity SoA arena
    pub generation: Vec<u32>,
    pub alive: Vec<bool>,
    pub visible: Vec<bool>,
    pub cast_shadow: Vec<bool>,
    pub receive_shadow: Vec<bool>,
    pub dirty_world: Vec<bool>,
    pub parent: Vec<u32>,
    pub local_pos: Vec<[f32; 3]>,
    pub local_rot: Vec<Quat>,
    pub local_scale: Vec<[f32; 3]>,
    pub world_matrix: Vec<Matrix>,
    pub world_aabb: Vec<([f32; 3], [f32; 3])>,
    /// True when `world_aabb[i]` for an animated model entity needs lazy exact evaluation
    /// before spatial queries or `entity:worldBounds()`.
    pub anim_bounds_dirty: Vec<bool>,
    pub source: Vec<EntityGeometrySource>,
    pub default_material: Vec<Option<Material3dHandle>>,
    pub slot_materials: Vec<SharedU64Map<usize, Material3dHandle>>,
    /// Preserves named material slot overrides (`slot_name -> (resolved_idx, handle)`)
    /// so GLB hot-reloads with reordered material slots rebind cleanly by name.
    pub named_slot_materials: Vec<SharedStringMap<(Option<usize>, Material3dHandle)>>,
    pub tint: Vec<[f32; 4]>,
    pub anim_state: Vec<Option<EntityAnimState>>,
    /// Sorted draw indices whose deformation fell back to rest-pose vertices on the last
    /// rendered frame due to the 64 MiB dynamic-vertex budget, so spatial queries agree
    /// primitive-for-primitive with rendered geometry.
    pub deform_fallback_draws: Vec<Vec<usize>>,
    pub collider: Vec<ColliderKind>,
    pub layer_mask: Vec<u32>,
    pub tags: Vec<String>,
    pub free_entities: Vec<u32>,
    pub live_entity_count: usize,

    // Procedural meshes, instanced batches, materials, lights, camera
    pub meshes: Vec<ProceduralMeshEntry>,
    pub free_meshes: Vec<u32>,
    pub live_mesh_count: usize,
    pub total_procedural_verts: usize,
    pub total_procedural_indices: usize,
    pub next_gpu_mesh_id: Rc<Cell<u64>>,
    /// Destroyed procedural GPU mesh IDs (only for uploaded meshes) waiting to be evicted.
    pub evicted_gpu_mesh_ids: Vec<u64>,

    pub batches: Vec<InstanceBatchEntry>,
    pub free_batches: Vec<u32>,
    pub total_batch_instances: usize,
    pub evicted_gpu_batch_ids: Vec<u64>,

    pub materials: Vec<MaterialInstanceEntry>,
    pub free_materials: Vec<u32>,
    pub live_material_count: usize,
    /// Input-owned `Material3D` handles keyed by input field name so input rebinding
    /// reclaims replaced instances instead of leaking the 128-material budget.
    pub input_owned_materials: SharedStringMap<Material3dHandle>,

    pub lights: Vec<Light3dEntry>,
    pub free_lights: Vec<u32>,
    pub live_light_count: usize,

    pub camera: Camera3dState,
    pub environment: Model3dEnvironmentPreset,
    pub exposure: f32,
    pub tone_mapping: Model3dToneMapping,
    pub shadow_mode: Scene3dShadowMode,
    pub background: Option<[f32; 4]>,

    // Runtime viewport & flags
    pub width: f32,
    pub height: f32,
    pub pixel_ratio: f32,
    pub reduced_motion: bool,
    pub elapsed_time: f32,
    pub last_dt: f32,

    // Per-callback queues & dirty flags
    pub pending_emits: Vec<(String, ScriptEventPayload)>,
    pub pending_emit_bytes: usize,
    pub pending_audio: Vec<Scene3dAudioCommand>,
    pub pending_audio_bytes: usize,
    pub pending_haptics: Vec<ScriptHapticRequest>,
    pub emits_this_callback: usize,
    pub audio_this_callback: usize,
    pub dirty_transforms: bool,
    pub dirty_render: bool,
    pub owner_node: NodeIdx,
    pub audio_owner_id: u64,

    // Missing asset dependencies recorded ONLY during initialization attempts so late-arriving
    // models/shaders can recover initialization without unbounded growth across callbacks.
    pub recording_missing_assets: bool,
    pub missing_models: Vec<ScriptAssetRef>,
    pub missing_materials: Vec<ScriptAssetRef>,

    // Live generation tokens for bound video inputs so cached Luau video tables
    // cannot bind a retired/reused VideoId after the input slot is cleared or dropped.
    pub next_video_token: u64,
    pub live_video_tokens: SharedU64Map<u64, VideoId>,
    pub input_video_tokens: SharedStringMap<u64>,
    pub next_crossfade_snapshot_id: u64,
    pub total_crossfade_snapshot_bytes: usize,
    /// Monotonic revision bumped whenever entity/batch material bindings or
    /// material slot liveness/generations change so `prewarm_registered_materials`
    /// can reuse cached usage bitsets in O(1) without rescanning entities.
    pub material_binding_revision: u64,

    // Shared immutable view of registered models/shaders/images for O(1) lookup from Luau
    pub registry: Rc<RefCell<Scene3dAssetRegistry>>,
}

impl Scene3dWorld {
    pub fn new(
        owner_node: NodeIdx,
        registry: Rc<RefCell<Scene3dAssetRegistry>>,
        next_gpu_mesh_id: Rc<Cell<u64>>,
    ) -> Self {
        Self {
            generation: Vec::new(),
            alive: Vec::new(),
            visible: Vec::new(),
            cast_shadow: Vec::new(),
            receive_shadow: Vec::new(),
            dirty_world: Vec::new(),
            parent: Vec::new(),
            local_pos: Vec::new(),
            local_rot: Vec::new(),
            local_scale: Vec::new(),
            world_matrix: Vec::new(),
            world_aabb: Vec::new(),
            anim_bounds_dirty: Vec::new(),
            source: Vec::new(),
            default_material: Vec::new(),
            slot_materials: Vec::new(),
            named_slot_materials: Vec::new(),
            tint: Vec::new(),
            anim_state: Vec::new(),
            deform_fallback_draws: Vec::new(),
            collider: Vec::new(),
            layer_mask: Vec::new(),
            tags: Vec::new(),
            free_entities: Vec::new(),
            live_entity_count: 0,
            meshes: Vec::new(),
            free_meshes: Vec::new(),
            live_mesh_count: 0,
            total_procedural_verts: 0,
            total_procedural_indices: 0,
            next_gpu_mesh_id,
            evicted_gpu_mesh_ids: Vec::new(),
            batches: Vec::new(),
            free_batches: Vec::new(),
            total_batch_instances: 0,
            evicted_gpu_batch_ids: Vec::new(),
            materials: Vec::new(),
            free_materials: Vec::new(),
            live_material_count: 0,
            input_owned_materials: SharedStringMap::new(),
            lights: Vec::new(),
            free_lights: Vec::new(),
            live_light_count: 0,
            camera: Camera3dState::default(),
            environment: Model3dEnvironmentPreset::Studio,
            exposure: 1.0,
            tone_mapping: Model3dToneMapping::AgX,
            shadow_mode: Scene3dShadowMode::None,
            background: None,
            width: 300.0,
            height: 300.0,
            pixel_ratio: 1.0,
            reduced_motion: false,
            elapsed_time: 0.0,
            last_dt: 0.0,
            pending_emits: Vec::new(),
            pending_emit_bytes: 0,
            pending_audio: Vec::new(),
            pending_audio_bytes: 0,
            pending_haptics: Vec::new(),
            emits_this_callback: 0,
            audio_this_callback: 0,
            dirty_transforms: true,
            dirty_render: true,
            owner_node,
            audio_owner_id: 0,
            recording_missing_assets: false,
            missing_models: Vec::new(),
            missing_materials: Vec::new(),
            next_video_token: 1,
            live_video_tokens: SharedU64Map::new(),
            input_video_tokens: SharedStringMap::new(),
            next_crossfade_snapshot_id: 1,
            total_crossfade_snapshot_bytes: 0,
            material_binding_revision: 0,
            registry,
        }
    }

    pub fn queue_haptic(&mut self, req: ScriptHapticRequest) {
        push_coalesced_script_haptic(&mut self.pending_haptics, req);
    }

    pub fn record_missing_model(&mut self, asset_ref: &ScriptAssetRef) {
        const MAX_MISSING_TRACKED: usize = 64;
        if self.recording_missing_assets
            && self.missing_models.len() < MAX_MISSING_TRACKED
            && !self.missing_models.iter().any(|m| m == asset_ref)
        {
            self.missing_models.push(asset_ref.clone());
        }
    }

    pub fn record_missing_material(&mut self, asset_ref: &ScriptAssetRef) {
        const MAX_MISSING_TRACKED: usize = 64;
        if self.recording_missing_assets
            && self.missing_materials.len() < MAX_MISSING_TRACKED
            && !self.missing_materials.iter().any(|m| m == asset_ref)
        {
            self.missing_materials.push(asset_ref.clone());
        }
    }

    pub fn bind_video_input(&mut self, name: &str, vid: VideoId) -> u64 {
        if let Some(&existing_tok) = self.input_video_tokens.get(name)
            && self.live_video_tokens.get(&existing_tok) == Some(&vid)
        {
            return existing_tok;
        }
        if let Some(old_tok) = self.input_video_tokens.remove(name) {
            self.live_video_tokens.remove(&old_tok);
        }
        let tok = self.next_video_token.max(1);
        self.next_video_token = tok.wrapping_add(1).max(1);
        self.live_video_tokens.insert(tok, vid);
        self.input_video_tokens.insert(name.to_owned(), tok);
        tok
    }

    pub fn clear_video_input(&mut self, name: &str) {
        if let Some(old_tok) = self.input_video_tokens.remove(name) {
            self.live_video_tokens.remove(&old_tok);
        }
    }

    pub fn clear_video_id_tokens(&mut self, vid: VideoId) {
        self.live_video_tokens.retain(|_, &mut v| v != vid);
        self.input_video_tokens
            .retain(|_, tok| self.live_video_tokens.contains_key(tok));
    }

    #[inline]
    pub fn resolve_video_token(&self, token: u64, vid: VideoId) -> Option<VideoId> {
        (self.live_video_tokens.get(&token) == Some(&vid)).then_some(vid)
    }

    #[inline]
    pub fn entity_alive(&self, h: Entity3dHandle) -> bool {
        let i = h.slot as usize;
        i < self.alive.len() && self.alive[i] && self.generation[i] == h.generation
    }

    #[inline]
    pub fn mesh_alive(&self, h: Mesh3dHandle) -> bool {
        self.meshes
            .get(h.slot as usize)
            .is_some_and(|m| m.alive && m.generation == h.generation)
    }

    #[inline]
    pub fn batch_alive(&self, h: Batch3dHandle) -> bool {
        self.batches
            .get(h.slot as usize)
            .is_some_and(|b| b.alive && b.generation == h.generation)
    }

    #[inline]
    pub fn material_alive(&self, h: Material3dHandle) -> bool {
        self.materials
            .get(h.slot as usize)
            .is_some_and(|m| m.alive && m.generation == h.generation)
    }

    /// Returns `true` iff `h` is alive AND bound to a valid `Material3d` shader
    /// (not detached by a non-`Material3d` shader hook replacement).
    #[inline]
    pub fn material_renderable(&self, h: Material3dHandle) -> bool {
        self.materials.get(h.slot as usize).is_some_and(|m| {
            m.alive && m.generation == h.generation && m.shader_asset_id != u32::MAX
        })
    }

    /// Returns `true` iff `h` is renderable on the active GPU cache (alive, bound
    /// to a valid `Material3d` shader, and not marked failed by GPU compilation).
    #[inline]
    pub fn material_renderable_with_gpu(
        &self,
        h: Material3dHandle,
        gpu: Option<(&Scene3dGpuCache, u32)>,
    ) -> bool {
        if !self.material_renderable(h) {
            return false;
        }
        let m = &self.materials[h.slot as usize];
        gpu.is_none_or(|(g, samples)| {
            !g.is_custom_material_failed_for_samples(m.shader_asset_id, samples)
        })
    }

    /// Returns `true` iff `h` is renderable for an instanced batch (`InstanceBatch3D`),
    /// matching `Scene3dGpuCache::execute_pass`'s instancing fallback check so batch
    /// alpha mode, culling, UBOs, and shadow eligibility never reflect a discarded shader.
    #[inline]
    pub fn material_renderable_instanced_with_gpu(
        &self,
        h: Material3dHandle,
        gpu: Option<(&Scene3dGpuCache, u32)>,
    ) -> bool {
        if !self.material_renderable_with_gpu(h, gpu) {
            return false;
        }
        let m = &self.materials[h.slot as usize];
        m.supports_instancing
            && gpu.is_none_or(|(g, samples)| {
                g.custom_material_supports_instancing_for_samples(m.shader_asset_id, samples)
                    != Some(false)
            })
    }

    #[inline]
    pub fn light_alive(&self, h: Light3dHandle) -> bool {
        self.lights
            .get(h.slot as usize)
            .is_some_and(|l| l.alive && l.generation == h.generation)
    }

    pub fn spawn_entity(&mut self, source: EntityGeometrySource) -> Result<Entity3dHandle, String> {
        if self.live_entity_count >= MAX_SCENE3D_ENTITIES {
            return Err(format!(
                "Scene3D entity budget exceeded (max {MAX_SCENE3D_ENTITIES})"
            ));
        }
        let slot = if let Some(reused) = self.free_entities.pop() {
            let i = reused as usize;
            self.generation[i] = self.generation[i].wrapping_add(1).max(1);
            self.alive[i] = true;
            self.visible[i] = true;
            self.cast_shadow[i] = true;
            self.receive_shadow[i] = true;
            self.dirty_world[i] = true;
            self.parent[i] = u32::MAX;
            self.local_pos[i] = [0.0; 3];
            self.local_rot[i] = quat::IDENTITY;
            self.local_scale[i] = [1.0; 3];
            self.world_matrix[i] = model_math::IDENTITY;
            self.world_aabb[i] = ([0.0; 3], [0.0; 3]);
            self.anim_bounds_dirty[i] = false;
            self.source[i] = source;
            self.default_material[i] = None;
            self.slot_materials[i].clear();
            self.named_slot_materials[i].clear();
            self.material_binding_revision = self.material_binding_revision.wrapping_add(1);
            self.tint[i] = [1.0; 4];
            self.anim_state[i] = None;
            self.deform_fallback_draws[i].clear();
            self.collider[i] = ColliderKind::Aabb;
            self.layer_mask[i] = 1;
            self.tags[i].clear();
            reused
        } else {
            let idx = self.alive.len() as u32;
            self.generation.push(1);
            self.alive.push(true);
            self.visible.push(true);
            self.cast_shadow.push(true);
            self.receive_shadow.push(true);
            self.dirty_world.push(true);
            self.parent.push(u32::MAX);
            self.local_pos.push([0.0; 3]);
            self.local_rot.push(quat::IDENTITY);
            self.local_scale.push([1.0; 3]);
            self.world_matrix.push(model_math::IDENTITY);
            self.world_aabb.push(([0.0; 3], [0.0; 3]));
            self.anim_bounds_dirty.push(false);
            self.source.push(source);
            self.default_material.push(None);
            self.slot_materials.push(SharedU64Map::new());
            self.named_slot_materials.push(SharedStringMap::new());
            self.tint.push([1.0; 4]);
            self.anim_state.push(None);
            self.deform_fallback_draws.push(Vec::new());
            self.collider.push(ColliderKind::Aabb);
            self.layer_mask.push(1);
            self.tags.push(String::new());
            idx
        };
        self.live_entity_count += 1;
        self.dirty_transforms = true;
        self.dirty_render = true;
        Ok(Entity3dHandle {
            slot,
            generation: self.generation[slot as usize],
        })
    }

    pub fn destroy_entity(&mut self, h: Entity3dHandle) {
        if !self.entity_alive(h) {
            return;
        }
        let target = h.slot;
        let i = target as usize;
        self.alive[i] = false;
        self.parent[i] = u32::MAX;
        self.slot_materials[i].clear();
        self.named_slot_materials[i].clear();
        self.material_binding_revision = self.material_binding_revision.wrapping_add(1);
        self.clear_entity_crossfade(i);
        self.anim_state[i] = None;
        self.anim_bounds_dirty[i] = false;
        self.deform_fallback_draws[i] = Vec::new();
        self.tags[i].clear();
        self.free_entities.push(target);
        self.live_entity_count = self.live_entity_count.saturating_sub(1);
        // Unparent any children cleanly (avoid dangling parent references).
        for ci in 0..self.alive.len() {
            if self.alive[ci] && self.parent[ci] == target {
                self.parent[ci] = u32::MAX;
                self.dirty_world[ci] = true;
            }
        }
        self.dirty_transforms = true;
        self.dirty_render = true;
    }

    pub fn set_entity_parent(
        &mut self,
        child: Entity3dHandle,
        parent: Option<Entity3dHandle>,
    ) -> Result<(), String> {
        if !self.entity_alive(child) {
            return Ok(());
        }
        let next_parent = match parent {
            Some(p) => {
                if !self.entity_alive(p) {
                    return Err("setParent: target parent entity is destroyed".to_owned());
                }
                // Cycle check in O(depth).
                let mut cur = p.slot;
                let mut steps = 0usize;
                while cur != u32::MAX {
                    if cur == child.slot {
                        return Err("setParent: cycle detected in entity hierarchy".to_owned());
                    }
                    steps += 1;
                    if steps > MAX_SCENE3D_ENTITIES {
                        return Err("setParent: hierarchy depth exceeded".to_owned());
                    }
                    cur = self.parent[cur as usize];
                }
                p.slot
            }
            None => u32::MAX,
        };
        self.parent[child.slot as usize] = next_parent;
        self.dirty_world[child.slot as usize] = true;
        self.dirty_transforms = true;
        self.dirty_render = true;
        Ok(())
    }

    pub fn alloc_procedural_mesh(
        &mut self,
        mesh: BakedMesh,
        bounds: Bounds,
        dynamic: bool,
    ) -> Result<Mesh3dHandle, String> {
        if self.live_mesh_count >= MAX_SCENE3D_PROCEDURAL_MESHES {
            return Err(format!(
                "Scene3D procedural mesh count exceeds cap {MAX_SCENE3D_PROCEDURAL_MESHES}"
            ));
        }
        let vcount = mesh.vertices.len();
        let icount = mesh.indices.len();
        if vcount > MAX_PROCEDURAL_VERTICES {
            return Err(format!(
                "Mesh3D vertex count {vcount} exceeds cap {MAX_PROCEDURAL_VERTICES}"
            ));
        }
        if icount > MAX_PROCEDURAL_INDICES {
            return Err(format!(
                "Mesh3D index count {icount} exceeds cap {MAX_PROCEDURAL_INDICES}"
            ));
        }
        if self.total_procedural_verts.saturating_add(vcount) > MAX_SCENE3D_TOTAL_PROCEDURAL_VERTS {
            return Err(format!(
                "Scene3D total procedural vertices exceed cap {MAX_SCENE3D_TOTAL_PROCEDURAL_VERTS}"
            ));
        }
        if self.total_procedural_indices.saturating_add(icount)
            > MAX_SCENE3D_TOTAL_PROCEDURAL_INDICES
        {
            return Err(format!(
                "Scene3D total procedural indices exceed cap {MAX_SCENE3D_TOTAL_PROCEDURAL_INDICES}"
            ));
        }
        let (vertex_bytes, index_bytes) = pack_baked_mesh_bytes(&mesh);
        let mut gpu_mesh_id = self.next_gpu_mesh_id.get();
        if gpu_mesh_id == 0 || gpu_mesh_id == CONTACT_SHADOW_MESH_ID {
            gpu_mesh_id = 1;
        }
        let mut next_id = gpu_mesh_id.wrapping_add(1);
        if next_id == 0 || next_id == CONTACT_SHADOW_MESH_ID {
            next_id = 1;
        }
        self.next_gpu_mesh_id.set(next_id);
        let slot = if let Some(reused) = self.free_meshes.pop() {
            let entry = &mut self.meshes[reused as usize];
            entry.generation = entry.generation.wrapping_add(1).max(1);
            entry.alive = true;
            entry.gpu_mesh_id = gpu_mesh_id;
            entry.gpu_uploaded = false;
            entry.revision = 1;
            entry.mesh = mesh;
            entry.bounds = bounds;
            entry.vertex_bytes = vertex_bytes;
            entry.index_bytes = index_bytes;
            entry.dynamic = dynamic;
            reused
        } else {
            let idx = self.meshes.len() as u32;
            self.meshes.push(ProceduralMeshEntry {
                generation: 1,
                alive: true,
                gpu_mesh_id,
                gpu_uploaded: false,
                revision: 1,
                mesh,
                bounds,
                vertex_bytes,
                index_bytes,
                dynamic,
            });
            idx
        };
        self.live_mesh_count += 1;
        self.total_procedural_verts += vcount;
        self.total_procedural_indices += icount;
        self.dirty_render = true;
        Ok(Mesh3dHandle {
            slot,
            generation: self.meshes[slot as usize].generation,
        })
    }

    /// Destroys a procedural mesh, reclaiming its vertex/index/mesh budgets, releasing
    /// CPU buffers, recycling its slot, and queueing GPU eviction only if it was uploaded.
    pub fn destroy_mesh(&mut self, h: Mesh3dHandle) {
        if !self.mesh_alive(h) {
            return;
        }
        let entry = &mut self.meshes[h.slot as usize];
        entry.alive = false;
        let vcount = entry.mesh.vertices.len();
        let icount = entry.mesh.indices.len();
        self.live_mesh_count = self.live_mesh_count.saturating_sub(1);
        self.total_procedural_verts = self.total_procedural_verts.saturating_sub(vcount);
        self.total_procedural_indices = self.total_procedural_indices.saturating_sub(icount);
        if entry.gpu_uploaded
            && entry.gpu_mesh_id != 0
            && entry.gpu_mesh_id != CONTACT_SHADOW_MESH_ID
        {
            self.evicted_gpu_mesh_ids.push(entry.gpu_mesh_id);
        }
        entry.gpu_uploaded = false;
        // Drop the four heap allocations rather than retaining peak capacity in the slot.
        entry.mesh.vertices = Vec::new();
        entry.mesh.indices = Vec::new();
        entry.vertex_bytes = Vec::new();
        entry.index_bytes = Vec::new();
        entry.bounds = Bounds {
            min: [f32::INFINITY; 3],
            max: [f32::NEG_INFINITY; 3],
        };
        self.free_meshes.push(h.slot);
        // Detach destroyed mesh from any referencing entities and batches so
        // raycasts, overlaps, and shadow passes never query dead geometry.
        for i in 0..self.alive.len() {
            if self.alive[i] && matches!(self.source[i], EntityGeometrySource::Mesh(mh) if mh == h)
            {
                self.source[i] = EntityGeometrySource::Empty;
                self.collider[i] = ColliderKind::None;
                self.dirty_world[i] = true;
            }
        }
        for b in &mut self.batches {
            if b.alive && matches!(b.source, EntityGeometrySource::Mesh(mh) if mh == h) {
                b.source = EntityGeometrySource::Empty;
                b.active_count = 0;
                b.dirty = true;
            }
        }
        self.dirty_transforms = true;
        self.dirty_render = true;
    }

    pub fn set_entity_tag(&mut self, handle: Entity3dHandle, tag: String) -> Result<(), String> {
        if !self.entity_alive(handle) {
            return Ok(());
        }
        if tag.len() > MAX_SCENE3D_ENTITY_TAG_BYTES {
            return Err(format!(
                "Entity3D tag length {} exceeds limit ({MAX_SCENE3D_ENTITY_TAG_BYTES} bytes)",
                tag.len()
            ));
        }
        self.tags[handle.slot as usize] = tag;
        Ok(())
    }

    pub fn update_mesh_positions(
        &mut self,
        handle: Mesh3dHandle,
        positions: &[[f32; 3]],
        recompute: bool,
    ) -> Result<(), String> {
        if !self.mesh_alive(handle) {
            return Ok(());
        }
        let entry = &mut self.meshes[handle.slot as usize];
        if positions.len() != entry.mesh.vertices.len() {
            return Err(format!(
                "Mesh3D:updatePositions expected {} vertices, got {}",
                entry.mesh.vertices.len(),
                positions.len()
            ));
        }
        // Validate every position before mutating any vertex so non-finite inputs
        // never leave CPU picking vertices out of sync with the packed GPU buffer.
        if positions
            .iter()
            .any(|p| !p[0].is_finite() || !p[1].is_finite() || !p[2].is_finite())
        {
            return Err("Mesh3D:updatePositions received non-finite position".to_owned());
        }
        for (v, &p) in entry.mesh.vertices.iter_mut().zip(positions.iter()) {
            v.position = p;
        }
        if recompute {
            recompute_mesh_normals(&mut entry.mesh);
        }
        entry.bounds = compute_mesh_bounds(&entry.mesh);
        if !entry.bounds.is_empty() {
            entry.mesh.local_center = [
                (entry.bounds.min[0] + entry.bounds.max[0]) * 0.5,
                (entry.bounds.min[1] + entry.bounds.max[1]) * 0.5,
                (entry.bounds.min[2] + entry.bounds.max[2]) * 0.5,
            ];
        } else {
            entry.mesh.local_center = [0.0; 3];
        }
        entry.vertex_bytes = entry.mesh.vertex_bytes();
        entry.revision = entry.revision.wrapping_add(1);
        for i in 0..self.alive.len() {
            if self.alive[i]
                && matches!(self.source[i], EntityGeometrySource::Mesh(mh) if mh == handle)
            {
                self.dirty_world[i] = true;
            }
        }
        self.dirty_transforms = true;
        self.dirty_render = true;
        Ok(())
    }

    pub fn spawn_batch(
        &mut self,
        source: EntityGeometrySource,
        max_count: usize,
        material: Option<Material3dHandle>,
    ) -> Result<Batch3dHandle, String> {
        if max_count == 0 {
            return Err("spawnBatch maxCount must be positive".to_owned());
        }
        if self.total_batch_instances.saturating_add(max_count) > MAX_SCENE3D_TOTAL_INSTANCES {
            return Err(format!(
                "Scene3D total instance budget exceeded (max {MAX_SCENE3D_TOTAL_INSTANCES})"
            ));
        }
        let data = InstanceBatchEntry::new_identity_bytes(max_count);
        let mut gpu_batch_id = self.next_gpu_mesh_id.get();
        if gpu_batch_id == 0 || gpu_batch_id == CONTACT_SHADOW_MESH_ID {
            gpu_batch_id = 1;
        }
        let mut next_id = gpu_batch_id.wrapping_add(1);
        if next_id == 0 || next_id == CONTACT_SHADOW_MESH_ID {
            next_id = 1;
        }
        self.next_gpu_mesh_id.set(next_id);
        let slot = if let Some(reused) = self.free_batches.pop() {
            let entry = &mut self.batches[reused as usize];
            entry.generation = entry.generation.wrapping_add(1).max(1);
            entry.alive = true;
            entry.visible = true;
            entry.cast_shadow = true;
            entry.source = source;
            entry.material = material;
            entry.max_count = max_count;
            entry.active_count = max_count;
            entry.data = data;
            entry.dirty = true;
            entry.gpu_batch_id = gpu_batch_id;
            entry.gpu_uploaded = false;
            entry.revision = 1;
            reused
        } else {
            let idx = self.batches.len() as u32;
            self.batches.push(InstanceBatchEntry {
                generation: 1,
                alive: true,
                visible: true,
                cast_shadow: true,
                source,
                material,
                max_count,
                active_count: max_count,
                data,
                dirty: true,
                gpu_batch_id,
                gpu_uploaded: false,
                revision: 1,
            });
            idx
        };
        self.total_batch_instances += max_count;
        self.material_binding_revision = self.material_binding_revision.wrapping_add(1);
        self.dirty_render = true;
        Ok(Batch3dHandle {
            slot,
            generation: self.batches[slot as usize].generation,
        })
    }

    pub fn destroy_batch(&mut self, h: Batch3dHandle) {
        if !self.batch_alive(h) {
            return;
        }
        let entry = &mut self.batches[h.slot as usize];
        entry.alive = false;
        let gpu_batch_id = entry.gpu_batch_id;
        let was_uploaded = entry.gpu_uploaded;
        entry.gpu_uploaded = false;
        self.total_batch_instances = self.total_batch_instances.saturating_sub(entry.max_count);
        entry.max_count = 0;
        entry.active_count = 0;
        entry.data = Vec::new();
        self.free_batches.push(h.slot);
        if was_uploaded && gpu_batch_id != 0 {
            self.evicted_gpu_batch_ids.push(gpu_batch_id);
        }
        self.material_binding_revision = self.material_binding_revision.wrapping_add(1);
        self.dirty_render = true;
    }

    pub fn create_material(
        &mut self,
        shader_ref: &ScriptAssetRef,
    ) -> Result<Material3dHandle, String> {
        if self.live_material_count >= MAX_SCENE3D_MATERIALS {
            return Err(format!(
                "Scene3D material budget exceeded (max {MAX_SCENE3D_MATERIALS})"
            ));
        }
        let label = shader_ref.display_label();
        let (shader_asset_id, ubo_bytes, uses_time, supports_instancing, shader_flags) = {
            let reg = self.registry.borrow();
            let Some(aid) = reg.resolve_shader(shader_ref) else {
                drop(reg);
                self.record_missing_material(shader_ref);
                return Err(format!("unknown Material3D shader '{label}'"));
            };
            let Some(asset) = reg.shaders_by_id.get(&aid) else {
                drop(reg);
                self.record_missing_material(shader_ref);
                return Err(format!("unregistered Material3D shader '{label}'"));
            };
            if asset.interface.hook_kind != ShaderHookKind::Material3d {
                let kind = asset.interface.hook_kind;
                drop(reg);
                self.record_missing_material(shader_ref);
                return Err(format!(
                    "shader '{label}' has hook kind {kind:?}, expected Material3d"
                ));
            }
            let buf = asset.interface.pack_inputs_ubo_dyn(&|_| None);
            let inst = material3d_artifact_supports_instancing(
                &asset.artifact_bytes,
                asset.provenance.as_ref(),
            );
            (
                aid,
                buf,
                asset.interface.reads.uses_time,
                inst,
                asset.interface.material_flags,
            )
        };
        let slot = if let Some(reused) = self.free_materials.pop() {
            let entry = &mut self.materials[reused as usize];
            entry.generation = entry.generation.wrapping_add(1).max(1);
            entry.alive = true;
            entry.shader_asset_id = shader_asset_id;
            entry.shader_ref = shader_ref.clone();
            entry.uniform_values.clear();
            entry.ubo_bytes = ubo_bytes;
            entry.alpha_mode_override = None;
            entry.double_sided_override = None;
            entry.image_bindings.clear();
            entry.video_bindings.clear();
            entry.shader_flags = shader_flags;
            entry.uses_time = uses_time;
            entry.supports_instancing = supports_instancing;
            reused
        } else {
            let idx = self.materials.len() as u32;
            self.materials.push(MaterialInstanceEntry {
                generation: 1,
                alive: true,
                shader_asset_id,
                shader_ref: shader_ref.clone(),
                uniform_values: SharedStringMap::new(),
                ubo_bytes,
                alpha_mode_override: None,
                double_sided_override: None,
                image_bindings: SharedU64Map::new(),
                video_bindings: SharedU64Map::new(),
                shader_flags,
                uses_time,
                supports_instancing,
            });
            idx
        };
        self.live_material_count += 1;
        self.material_binding_revision = self.material_binding_revision.wrapping_add(1);
        self.dirty_render = true;
        Ok(Material3dHandle {
            slot,
            generation: self.materials[slot as usize].generation,
        })
    }

    pub fn destroy_material(&mut self, h: Material3dHandle) {
        if !self.material_alive(h) {
            return;
        }
        let m = &mut self.materials[h.slot as usize];
        m.alive = false;
        m.uniform_values.clear();
        m.ubo_bytes.clear();
        m.image_bindings.clear();
        m.video_bindings.clear();
        m.uses_time = false;
        self.live_material_count = self.live_material_count.saturating_sub(1);
        self.free_materials.push(h.slot);
        self.material_binding_revision = self.material_binding_revision.wrapping_add(1);
        self.dirty_render = true;
    }

    pub fn clone_material(&mut self, src: Material3dHandle) -> Result<Material3dHandle, String> {
        if !self.material_alive(src) {
            return Err("Material3D:clone called on destroyed material".to_owned());
        }
        if self.live_material_count >= MAX_SCENE3D_MATERIALS {
            return Err(format!(
                "Scene3D material budget exceeded (max {MAX_SCENE3D_MATERIALS})"
            ));
        }
        let cloned = self.materials[src.slot as usize].clone();
        let slot = if let Some(reused) = self.free_materials.pop() {
            let generation = self.materials[reused as usize]
                .generation
                .wrapping_add(1)
                .max(1);
            self.materials[reused as usize] = MaterialInstanceEntry {
                generation,
                alive: true,
                ..cloned
            };
            reused
        } else {
            let idx = self.materials.len() as u32;
            self.materials.push(MaterialInstanceEntry {
                generation: 1,
                alive: true,
                ..cloned
            });
            idx
        };
        self.live_material_count += 1;
        self.material_binding_revision = self.material_binding_revision.wrapping_add(1);
        self.dirty_render = true;
        Ok(Material3dHandle {
            slot,
            generation: self.materials[slot as usize].generation,
        })
    }

    pub fn set_material_uniform(
        &mut self,
        handle: Material3dHandle,
        field_name: &str,
        value: ShaderUniformValue,
    ) -> Result<(), String> {
        if !self.material_alive(handle) {
            return Ok(());
        }
        let aid = self.materials[handle.slot as usize].shader_asset_id;
        let reg = self.registry.borrow();
        let Some(asset) = reg.shaders_by_id.get(&aid) else {
            return Ok(());
        };
        if !asset.interface.fields.iter().any(|u| u.name == field_name) {
            return Err(format!(
                "Material3D '{}': unknown uniform '{field_name}'",
                self.materials[handle.slot as usize]
                    .shader_ref
                    .display_label()
            ));
        }
        let m = &mut self.materials[handle.slot as usize];
        m.uniform_values.insert(field_name.to_owned(), value);
        m.ubo_bytes = asset
            .interface
            .pack_inputs_ubo_dyn(&|k| m.uniform_values.get(k).copied());
        self.dirty_render = true;
        Ok(())
    }

    pub fn add_light(&mut self, light: Light3dEntry) -> Result<Light3dHandle, String> {
        if self.live_light_count >= MAX_SCENE3D_DYNAMIC_LIGHTS {
            return Err(format!(
                "Scene3D dynamic light budget exceeded (max {MAX_SCENE3D_DYNAMIC_LIGHTS})"
            ));
        }
        let slot = if let Some(reused) = self.free_lights.pop() {
            let generation = self.lights[reused as usize]
                .generation
                .wrapping_add(1)
                .max(1);
            self.lights[reused as usize] = Light3dEntry {
                generation,
                alive: true,
                ..light
            };
            reused
        } else {
            let idx = self.lights.len() as u32;
            self.lights.push(Light3dEntry {
                generation: 1,
                alive: true,
                ..light
            });
            idx
        };
        self.live_light_count += 1;
        self.dirty_render = true;
        Ok(Light3dHandle {
            slot,
            generation: self.lights[slot as usize].generation,
        })
    }

    pub fn destroy_light(&mut self, h: Light3dHandle) {
        if !self.light_alive(h) {
            return;
        }
        self.lights[h.slot as usize].alive = false;
        self.free_lights.push(h.slot);
        self.live_light_count = self.live_light_count.saturating_sub(1);
        self.dirty_render = true;
    }

    pub fn emit_event(&mut self, name: String, payload: ScriptEventPayload) -> Result<(), String> {
        if self.emits_this_callback >= MAX_SCENE3D_EMITS_PER_CALLBACK {
            return Err(format!(
                "scene:emit exceeded per-callback limit ({MAX_SCENE3D_EMITS_PER_CALLBACK})"
            ));
        }
        if name.len() > MAX_SCENE3D_EVENT_NAME_BYTES {
            return Err(format!(
                "scene:emit event name exceeded {MAX_SCENE3D_EVENT_NAME_BYTES} bytes"
            ));
        }
        let pbytes = script_event_payload_bytes(&payload);
        if pbytes > MAX_SCENE3D_EVENT_PAYLOAD_BYTES {
            return Err(format!(
                "scene:emit payload exceeded {MAX_SCENE3D_EVENT_PAYLOAD_BYTES} bytes"
            ));
        }
        let entry_bytes = script_event_bytes(&name, &payload);
        if self.pending_emit_bytes.saturating_add(entry_bytes) > MAX_SCENE3D_PENDING_EVENT_BYTES {
            return Err(format!(
                "scene:emit aggregate byte budget exceeded ({MAX_SCENE3D_PENDING_EVENT_BYTES} bytes)"
            ));
        }
        self.emits_this_callback += 1;
        self.pending_emit_bytes = self.pending_emit_bytes.saturating_add(entry_bytes);
        self.pending_emits.push((name, payload));
        Ok(())
    }

    pub fn queue_audio(&mut self, cmd: Scene3dAudioCommand) -> Result<(), String> {
        if self.audio_this_callback >= MAX_SCENE3D_AUDIO_CMDS_PER_CALLBACK {
            return Err(format!(
                "AudioClip command limit exceeded ({MAX_SCENE3D_AUDIO_CMDS_PER_CALLBACK})"
            ));
        }
        if cmd.path.len() > MAX_SCENE3D_AUDIO_PATH_BYTES {
            return Err(format!(
                "AudioClip path exceeded {MAX_SCENE3D_AUDIO_PATH_BYTES} bytes"
            ));
        }
        let cbytes = audio_cmd_bytes(&cmd);
        if self.pending_audio_bytes.saturating_add(cbytes) > MAX_SCENE3D_PENDING_AUDIO_BYTES {
            return Err(format!(
                "AudioClip aggregate byte budget exceeded ({MAX_SCENE3D_PENDING_AUDIO_BYTES} bytes)"
            ));
        }
        self.audio_this_callback += 1;
        self.pending_audio_bytes = self.pending_audio_bytes.saturating_add(cbytes);
        self.pending_audio.push(cmd);
        Ok(())
    }

    /// Recomputes world matrices and world AABBs for all alive entities in parent-before-child order.
    pub fn update_world_transforms(&mut self) {
        if !self.dirty_transforms {
            return;
        }
        let n = self.alive.len();
        let mut computed = vec![false; n];
        let mut changed_world = vec![false; n];
        let mut stack = Vec::with_capacity(16);
        let reg = self.registry.borrow();

        for i in 0..n {
            if !self.alive[i] || computed[i] {
                continue;
            }
            stack.clear();
            let mut cur = i;
            let mut guard = 0usize;
            while cur < n && self.alive[cur] && !computed[cur] && guard <= n {
                stack.push(cur);
                let p = self.parent[cur];
                if p == u32::MAX || (p as usize) >= n || !self.alive[p as usize] {
                    break;
                }
                cur = p as usize;
                guard += 1;
            }
            while let Some(idx) = stack.pop() {
                let p = self.parent[idx];
                let parent_changed = p != u32::MAX
                    && (p as usize) < n
                    && self.alive[p as usize]
                    && changed_world[p as usize];
                if !self.dirty_world[idx] && !parent_changed {
                    computed[idx] = true;
                    continue;
                }
                let local = model_math::trs(
                    self.local_pos[idx],
                    self.local_rot[idx],
                    self.local_scale[idx],
                );
                let world = if p != u32::MAX && (p as usize) < n && self.alive[p as usize] {
                    model_math::multiply(&self.world_matrix[p as usize], &local)
                } else {
                    local
                };
                self.world_matrix[idx] = world;
                self.dirty_world[idx] = false;
                changed_world[idx] = true;
                if self.anim_state[idx].is_some()
                    && matches!(self.source[idx], EntityGeometrySource::Model { .. })
                {
                    // Defer expensive pose/vertex deformation bounds evaluation until a
                    // spatial query or `entity:worldBounds()` actually inspects this entity.
                    self.anim_bounds_dirty[idx] = true;
                } else {
                    let (lmin, lmax) = self.entity_local_bounds_with_registry(idx, &reg);
                    self.world_aabb[idx] = spatial::transform_aabb(lmin, lmax, &world);
                    self.anim_bounds_dirty[idx] = false;
                    self.deform_fallback_draws[idx].clear();
                }
                computed[idx] = true;
            }
        }
        self.dirty_transforms = false;
    }

    /// Lazily resolves and caches exact world-space AABB for entity `idx` (evaluating
    /// animated pose/deformation only when `anim_bounds_dirty[idx]` is set).
    fn ensure_entity_world_aabb(
        &mut self,
        idx: usize,
        reg: &Scene3dAssetRegistry,
    ) -> ([f32; 3], [f32; 3]) {
        let mut cache = CompactKeyHashMap::new();
        let mut budget = MAX_SCENE3D_SPATIAL_QUERY_DEFORM_VERTICES;
        self.ensure_entity_world_aabb_budgeted(idx, reg, &mut cache, None, &mut budget)
    }

    /// Resolves world-space AABB for entity `idx`, sharing evaluated local-space
    /// bounds (and optional narrow-phase deformed triangle meshes) across identical
    /// animated poses and capping total per-query vertex deformation work to
    /// `remaining_deform_verts` with an O(1) precomputed fallback.
    fn ensure_entity_world_aabb_budgeted(
        &mut self,
        idx: usize,
        reg: &Scene3dAssetRegistry,
        pose_cache: &mut CompactKeyHashMap<SpatialPoseCacheKey, ([f32; 3], [f32; 3], bool)>,
        pose_mesh_cache: Option<
            &mut CompactKeyHashMap<SpatialPoseCacheKey, Option<Vec<CachedRayMeshDraw>>>,
        >,
        remaining_deform_verts: &mut usize,
    ) -> ([f32; 3], [f32; 3]) {
        if self.anim_bounds_dirty[idx] {
            let world = self.world_matrix[idx];
            if let (
                EntityGeometrySource::Model {
                    asset_id,
                    normalize,
                },
                Some(anim),
            ) = (self.source[idx], self.anim_state[idx].as_ref())
            {
                let key = Self::spatial_pose_cache_key(
                    asset_id,
                    normalize,
                    anim,
                    self.deform_fallback_draws
                        .get(idx)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]),
                );
                let cached = if let Some(&hit) = pose_cache.get(&key) {
                    Some(hit)
                } else {
                    let computed = self.evaluated_model_local_bounds(
                        idx,
                        reg,
                        &key,
                        pose_mesh_cache,
                        remaining_deform_verts,
                    );
                    if let Some(entry) = computed {
                        pose_cache.insert(key, entry);
                    }
                    computed
                };
                if let Some((lmin, lmax, exact)) = cached {
                    let waabb = spatial::transform_aabb(lmin, lmax, &world);
                    if exact {
                        self.world_aabb[idx] = waabb;
                        self.anim_bounds_dirty[idx] = false;
                    }
                    return waabb;
                }
            }
            let (lmin, lmax) = self.entity_local_bounds_with_registry(idx, reg);
            self.world_aabb[idx] = spatial::transform_aabb(lmin, lmax, &world);
            self.anim_bounds_dirty[idx] = false;
        }
        self.world_aabb[idx]
    }

    fn spatial_pose_cache_key(
        asset_id: u32,
        normalize: bool,
        anim: &EntityAnimState,
        fallback_draws: &[usize],
    ) -> SpatialPoseCacheKey {
        let f32_bits = |v: f32| {
            if !v.is_finite() || v == 0.0 {
                0u32
            } else {
                v.to_bits()
            }
        };
        let crossfade = anim.crossfade.as_ref().map(|cf| {
            let from = match &cf.from {
                CrossfadeFrom::Rest => SpatialCrossfadeFromKey::Rest,
                CrossfadeFrom::Clip {
                    clip_index, time, ..
                } => SpatialCrossfadeFromKey::Clip(*clip_index, f32_bits(*time)),
                CrossfadeFrom::Snapshot { snapshot_id, .. } => {
                    SpatialCrossfadeFromKey::Snapshot(*snapshot_id)
                }
            };
            SpatialCrossfadeKey {
                from,
                alpha_bits: f32_bits(cf.alpha()),
            }
        });
        let bone_overrides: Vec<(usize, [u32; 4], u8, u32)> = anim
            .bone_overrides
            .iter()
            .map(|ov| {
                let mode_tag = match ov.mode {
                    nux_model3d::BoneOverrideMode::Replace => 0u8,
                    nux_model3d::BoneOverrideMode::Additive => 1u8,
                };
                (
                    ov.node,
                    [
                        f32_bits(ov.rotation[0]),
                        f32_bits(ov.rotation[1]),
                        f32_bits(ov.rotation[2]),
                        f32_bits(ov.rotation[3]),
                    ],
                    mode_tag,
                    f32_bits(ov.weight),
                )
            })
            .collect();
        let morph_overrides: Vec<(Option<usize>, String, u32)> = anim
            .morph_overrides
            .iter()
            .map(|m| match m {
                nux_model3d::MorphWeightOverride::Index(i, w) => {
                    (Some(*i), String::new(), f32_bits(*w))
                }
                nux_model3d::MorphWeightOverride::Named(n, w) => (None, n.clone(), f32_bits(*w)),
            })
            .collect();
        SpatialPoseCacheKey {
            asset_id,
            normalize,
            clip_index: anim.clip_index,
            time_bits: f32_bits(anim.time),
            crossfade,
            bone_overrides,
            morph_overrides,
            fallback_draws: fallback_draws.to_vec(),
        }
    }

    pub fn entity_world_aabb(&mut self, idx: usize) -> ([f32; 3], [f32; 3]) {
        self.update_world_transforms();
        let reg_rc = Rc::clone(&self.registry);
        let reg = reg_rc.borrow();
        self.ensure_entity_world_aabb(idx, &reg)
    }

    fn entity_local_bounds_with_registry(
        &self,
        idx: usize,
        reg: &Scene3dAssetRegistry,
    ) -> ([f32; 3], [f32; 3]) {
        match self.source[idx] {
            EntityGeometrySource::Empty => ([-0.1; 3], [0.1; 3]),
            EntityGeometrySource::Model {
                asset_id,
                normalize,
            } => {
                if let Some(asset) = reg.models_by_id.get(&asset_id) {
                    if normalize {
                        (asset.baked.norm_min, asset.baked.norm_max)
                    } else if !asset.model.bounds.is_empty() {
                        (asset.model.bounds.min, asset.model.bounds.max)
                    } else {
                        ([-0.5; 3], [0.5; 3])
                    }
                } else {
                    ([-0.5; 3], [0.5; 3])
                }
            }
            EntityGeometrySource::Mesh(mh) => {
                if self.mesh_alive(mh) {
                    let b = self.meshes[mh.slot as usize].bounds;
                    if !b.is_empty() {
                        (b.min, b.max)
                    } else {
                        ([-0.5; 3], [0.5; 3])
                    }
                } else {
                    ([-0.5; 3], [0.5; 3])
                }
            }
        }
    }

    /// Performs a Rust-native raycast against visible entities with `collider != None`.
    pub fn raycast_all(
        &mut self,
        origin: [f32; 3],
        dir: [f32; 3],
        max_dist: f32,
        layer_mask: u32,
    ) -> Vec<RaycastHit> {
        if !origin.iter().all(|v| v.is_finite())
            || !dir.iter().all(|v| v.is_finite())
            || !max_dist.is_finite()
            || max_dist <= 0.0
        {
            return Vec::new();
        }
        let dlen = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt();
        if !dlen.is_finite() || dlen <= 1e-6 {
            return Vec::new();
        }
        let ndir = [dir[0] / dlen, dir[1] / dlen, dir[2] / dlen];
        self.update_world_transforms();
        let reg_rc = Rc::clone(&self.registry);
        let reg = reg_rc.borrow();
        let mut raw_hits: Vec<(usize, [f32; 3], [f32; 3], f32)> = Vec::new();
        let mut pose_bounds_cache: CompactKeyHashMap<
            SpatialPoseCacheKey,
            ([f32; 3], [f32; 3], bool),
        > = CompactKeyHashMap::new();
        let mut pose_mesh_cache: CompactKeyHashMap<
            SpatialPoseCacheKey,
            Option<Vec<CachedRayMeshDraw>>,
        > = CompactKeyHashMap::new();
        let mut remaining_deform_verts = MAX_SCENE3D_SPATIAL_QUERY_DEFORM_VERTICES;
        let any_mesh_collider = self.collider.iter().any(|&c| c == ColliderKind::Mesh);

        for i in 0..self.alive.len() {
            if !self.alive[i]
                || !self.visible[i]
                || self.collider[i] == ColliderKind::None
                || (self.layer_mask[i] & layer_mask) == 0
                || matches!(self.source[i], EntityGeometrySource::Mesh(mh) if !self.mesh_alive(mh))
            {
                continue;
            }
            let world = self.world_matrix[i];
            let has_anim_model = self.anim_state[i].is_some()
                && matches!(self.source[i], EntityGeometrySource::Model { .. });
            // Lazily compute and cache animated bounds only for collidable candidates,
            // sharing pose evaluations and deformed narrow-phase meshes across clones
            // so picking never spends deformation budget twice.
            let (wmin, wmax) = self.ensure_entity_world_aabb_budgeted(
                i,
                &reg,
                &mut pose_bounds_cache,
                any_mesh_collider.then_some(&mut pose_mesh_cache),
                &mut remaining_deform_verts,
            );
            // For `ColliderKind::Sphere`, the bounding sphere (half-diagonal radius)
            // strictly encloses the geometry AABB, so test the sphere directly without
            // rejecting rays that pass through the sphere corners outside the box.
            if self.collider[i] != ColliderKind::Sphere
                && spatial::ray_aabb(origin, ndir, wmin, wmax, max_dist).is_none()
            {
                continue;
            }
            let (lmin, lmax) = self.entity_local_bounds_with_registry(i, &reg);
            let narrow = match self.collider[i] {
                ColliderKind::None => None,
                ColliderKind::Aabb => {
                    if has_anim_model {
                        spatial::ray_aabb(origin, ndir, wmin, wmax, max_dist)
                    } else {
                        match spatial::invert_mat4(&world) {
                            Some(inv) => spatial::ray_obb_local(
                                origin, ndir, lmin, lmax, &world, &inv, max_dist,
                            ),
                            None => spatial::ray_aabb(origin, ndir, wmin, wmax, max_dist),
                        }
                    }
                }
                ColliderKind::Sphere => {
                    let center = [
                        (wmin[0] + wmax[0]) * 0.5,
                        (wmin[1] + wmax[1]) * 0.5,
                        (wmin[2] + wmax[2]) * 0.5,
                    ];
                    let ext = [
                        (wmax[0] - wmin[0]) * 0.5,
                        (wmax[1] - wmin[1]) * 0.5,
                        (wmax[2] - wmin[2]) * 0.5,
                    ];
                    let radius = (ext[0] * ext[0] + ext[1] * ext[1] + ext[2] * ext[2]).sqrt();
                    spatial::ray_sphere(origin, ndir, center, radius, max_dist)
                }
                ColliderKind::Mesh => {
                    match self.ray_entity_mesh(
                        i,
                        origin,
                        ndir,
                        max_dist,
                        &world,
                        &reg,
                        &mut pose_mesh_cache,
                        &mut remaining_deform_verts,
                    ) {
                        MeshNarrowPhase::Hit(dist, normal) => Some((dist, normal)),
                        MeshNarrowPhase::Miss => None,
                        MeshNarrowPhase::Unavailable => {
                            if has_anim_model {
                                spatial::ray_aabb(origin, ndir, wmin, wmax, max_dist)
                            } else {
                                match spatial::invert_mat4(&world) {
                                    Some(inv) => spatial::ray_obb_local(
                                        origin, ndir, lmin, lmax, &world, &inv, max_dist,
                                    ),
                                    None => spatial::ray_aabb(origin, ndir, wmin, wmax, max_dist),
                                }
                            }
                        }
                    }
                }
            };
            if let Some((dist, normal)) = narrow {
                let point = [
                    origin[0] + ndir[0] * dist,
                    origin[1] + ndir[1] * dist,
                    origin[2] + ndir[2] * dist,
                ];
                raw_hits.push((i, point, normal, dist));
            }
        }
        crate::compact_sort::sort_by(&mut raw_hits, |a, b| a.3.total_cmp(&b.3));
        raw_hits.truncate(MAX_SCENE3D_RAYCAST_ALL_HITS);
        raw_hits
            .into_iter()
            .map(|(i, point, normal, distance)| RaycastHit {
                entity: Entity3dHandle {
                    slot: i as u32,
                    generation: self.generation[i],
                },
                point,
                normal,
                distance,
                tag: self.tags[i].clone(),
            })
            .collect()
    }

    /// Evaluates entity-local animated AABB for model `idx`, returning
    /// `(local_min, local_max, exact)` where `exact == false` if the per-query
    /// deformation vertex budget was reached and O(1) rest primitive bounds were used.
    /// When `pose_mesh_cache` is supplied, also populates the narrow-phase mesh draws
    /// from the same deformation pass so mesh raycasts never spend budget twice.
    fn evaluated_model_local_bounds(
        &self,
        idx: usize,
        reg: &Scene3dAssetRegistry,
        cache_key: &SpatialPoseCacheKey,
        pose_mesh_cache: Option<
            &mut CompactKeyHashMap<SpatialPoseCacheKey, Option<Vec<CachedRayMeshDraw>>>,
        >,
        remaining_deform_verts: &mut usize,
    ) -> Option<([f32; 3], [f32; 3], bool)> {
        let EntityGeometrySource::Model {
            asset_id,
            normalize,
        } = self.source[idx]
        else {
            return None;
        };
        let anim = self.anim_state[idx].as_ref()?;
        let asset = reg.models_by_id.get(&asset_id)?;
        let p = evaluate_entity_pose(&asset.model, anim);
        let worlds = asset.model.world_matrices(&p.locals);
        let has_skin = asset.baked.draws.iter().any(|d| d.skin.is_some());
        let skins: Vec<Vec<Matrix>> = if has_skin {
            (0..asset.model.skins.len())
                .map(|si| skin_matrices(&asset.model, si, &worlds))
                .collect()
        } else {
            Vec::new()
        };
        let base_xform = if normalize {
            asset.baked.normalization_matrix()
        } else {
            model_math::IDENTITY
        };
        let collect_mesh_draws = pose_mesh_cache
            .as_ref()
            .is_some_and(|cache| !cache.contains_key(cache_key))
            && {
                let total_tris: usize = asset
                    .baked
                    .draws
                    .iter()
                    .filter_map(|d| asset.baked.meshes.get(d.mesh_index))
                    .map(|m| m.indices.len() / 3)
                    .sum();
                total_tris > 0 && total_tris <= MAX_SCENE3D_MESH_COLLIDER_TRIANGLES
            };
        let mut cached_draws: Vec<CachedRayMeshDraw> = if collect_mesh_draws {
            Vec::with_capacity(asset.baked.draws.len())
        } else {
            Vec::new()
        };
        let mut cached_draws_complete = collect_mesh_draws;

        let mut bmin = [f32::INFINITY; 3];
        let mut bmax = [f32::NEG_INFINITY; 3];
        let mut any = false;
        let mut exact = true;
        #[inline]
        fn expand_pt(bmin: &mut [f32; 3], bmax: &mut [f32; 3], any: &mut bool, pt: [f32; 3]) {
            if pt.iter().all(|v| v.is_finite()) {
                for c in 0..3 {
                    bmin[c] = bmin[c].min(pt[c]);
                    bmax[c] = bmax[c].max(pt[c]);
                }
                *any = true;
            }
        }
        #[inline]
        fn expand_aabb(
            bmin: &mut [f32; 3],
            bmax: &mut [f32; 3],
            any: &mut bool,
            amin: [f32; 3],
            amax: [f32; 3],
        ) {
            if amin.iter().all(|v| v.is_finite()) && amax.iter().all(|v| v.is_finite()) {
                for c in 0..3 {
                    bmin[c] = bmin[c].min(amin[c]);
                    bmax[c] = bmax[c].max(amax[c]);
                }
                *any = true;
            }
        }

        let fallback_draws = self
            .deform_fallback_draws
            .get(idx)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let prim_bounds_list = reg.model_prim_bounds.get(&asset_id);
        let prim_morph_bounds_list = reg.model_prim_morph_bounds.get(&asset_id);
        #[inline]
        fn conservative_morph_aabb(
            rest: ([f32; 3], [f32; 3]),
            morph_info: Option<&PrimMorphBounds>,
            weights: &[f32],
        ) -> ([f32; 3], [f32; 3]) {
            let Some((base_min, base_max, deltas)) = morph_info else {
                return rest;
            };
            let mut pmin = *base_min;
            let mut pmax = *base_max;
            for (ti, &wt) in weights.iter().enumerate() {
                if !wt.is_finite() || wt == 0.0 {
                    continue;
                }
                if let Some(&(dmin, dmax)) = deltas.get(ti) {
                    for c in 0..3 {
                        let a = dmin[c] * wt;
                        let b = dmax[c] * wt;
                        pmin[c] += a.min(b);
                        pmax[c] += a.max(b);
                    }
                }
            }
            (pmin, pmax)
        }
        for (draw_idx, draw) in asset.baked.draws.iter().enumerate() {
            let Some(mesh) = asset.baked.meshes.get(draw.mesh_index) else {
                continue;
            };
            // Match `draw_scene3d`'s per-primitive vertex budget (MAX_BAKED_VERTICES)
            // and per-primitive dynamic-vertex budget fallback so picking and bounds
            // agree primitive-for-primitive with rendered geometry.
            let prim_fell_back = fallback_draws.binary_search(&draw_idx).is_ok();
            let vcount = mesh.vertices.len();
            let allow_deform = !prim_fell_back && vcount <= MAX_BAKED_VERTICES;
            let prim_morphs = p.weights.get(draw.node).map(Vec::as_slice).unwrap_or(&[]);
            if let Some(skin_idx) = draw.skin
                && allow_deform
                && let Some(mats) = skins.get(skin_idx)
            {
                if *remaining_deform_verts >= vcount
                    && let Some(prim) = asset
                        .model
                        .meshes
                        .get(mesh.mesh)
                        .and_then(|m| m.primitives.get(mesh.primitive))
                    && let Ok((verts, indices, _)) = bake_primitive_deformed(
                        prim,
                        (!prim_morphs.is_empty()).then_some(prim_morphs),
                        Some(mats.as_slice()),
                        MAX_BAKED_VERTICES,
                        MAX_BAKED_INDICES,
                    )
                {
                    *remaining_deform_verts -= vcount;
                    for v in &verts {
                        expand_pt(
                            &mut bmin,
                            &mut bmax,
                            &mut any,
                            model_math::transform_point(&base_xform, v.position),
                        );
                    }
                    if cached_draws_complete {
                        cached_draws.push(CachedRayMeshDraw::Deformed {
                            positions: verts.into_iter().map(|v| v.position).collect(),
                            indices,
                            local_xform: model_math::IDENTITY,
                        });
                    }
                    continue;
                } else if *remaining_deform_verts < vcount {
                    // Spatial query budget exceeded: conservatively bound the morphed
                    // primitive across joint matrices in O(targets + joints) without per-vertex work.
                    exact = false;
                    cached_draws_complete = false;
                    if let Some(&rest) = prim_bounds_list.and_then(|v| v.get(draw.mesh_index)) {
                        let morph_info = prim_morph_bounds_list
                            .and_then(|v| v.get(draw.mesh_index))
                            .and_then(|o| o.as_ref());
                        let (pmin, pmax) = conservative_morph_aabb(rest, morph_info, prim_morphs);
                        let (rmin, rmax) = spatial::transform_aabb(pmin, pmax, &base_xform);
                        expand_aabb(&mut bmin, &mut bmax, &mut any, rmin, rmax);
                        for jm in mats {
                            let combined = model_math::multiply(&base_xform, jm);
                            let (jmin, jmax) = spatial::transform_aabb(pmin, pmax, &combined);
                            expand_aabb(&mut bmin, &mut bmax, &mut any, jmin, jmax);
                        }
                    }
                    continue;
                }
            }
            let nw = if draw.skin.is_some() {
                model_math::IDENTITY
            } else {
                worlds.get(draw.node).copied().unwrap_or(draw.world)
            };
            let m = if draw.skin.is_some() {
                // Baked skinned vertices are already in model/skeleton space and the
                // rendering path uses an identity node transform for skinned draws.
                base_xform
            } else {
                model_math::multiply(&base_xform, &nw)
            };
            let rest_weights = asset.model.rest_morph_weights(draw.node);
            let needs_morph = allow_deform
                && draw.skin.is_none()
                && prim_morphs != rest_weights.as_slice()
                && asset
                    .model
                    .meshes
                    .get(mesh.mesh)
                    .and_then(|mm| mm.primitives.get(mesh.primitive))
                    .is_some_and(|prim| !prim.morph_targets.is_empty());
            let mut morph_budget_exceeded = false;
            if needs_morph {
                if *remaining_deform_verts >= vcount
                    && let Some(prim) = asset
                        .model
                        .meshes
                        .get(mesh.mesh)
                        .and_then(|mm| mm.primitives.get(mesh.primitive))
                    && let Ok((verts, indices, _)) = bake_primitive_deformed(
                        prim,
                        (!prim_morphs.is_empty()).then_some(prim_morphs),
                        None,
                        MAX_BAKED_VERTICES,
                        MAX_BAKED_INDICES,
                    )
                {
                    *remaining_deform_verts -= vcount;
                    for v in &verts {
                        expand_pt(
                            &mut bmin,
                            &mut bmax,
                            &mut any,
                            model_math::transform_point(&m, v.position),
                        );
                    }
                    if cached_draws_complete {
                        cached_draws.push(CachedRayMeshDraw::Deformed {
                            positions: verts.into_iter().map(|v| v.position).collect(),
                            indices,
                            local_xform: nw,
                        });
                    }
                    continue;
                } else if *remaining_deform_verts < vcount {
                    exact = false;
                    cached_draws_complete = false;
                    morph_budget_exceeded = true;
                }
            }
            if cached_draws_complete {
                cached_draws.push(CachedRayMeshDraw::Rest {
                    mesh_index: draw.mesh_index,
                    local_xform: nw,
                });
            }
            // Non-deformed or fallback primitive: transform O(1) precomputed AABB
            // (incorporating conservative morph delta bounds if morph budget was exhausted).
            if let Some(&rest) = prim_bounds_list.and_then(|v| v.get(draw.mesh_index)) {
                let (pmin, pmax) = if morph_budget_exceeded {
                    let morph_info = prim_morph_bounds_list
                        .and_then(|v| v.get(draw.mesh_index))
                        .and_then(|o| o.as_ref());
                    conservative_morph_aabb(rest, morph_info, prim_morphs)
                } else {
                    rest
                };
                let (tmin, tmax) = spatial::transform_aabb(pmin, pmax, &m);
                expand_aabb(&mut bmin, &mut bmax, &mut any, tmin, tmax);
            } else {
                for v in &mesh.vertices {
                    expand_pt(
                        &mut bmin,
                        &mut bmax,
                        &mut any,
                        model_math::transform_point(&m, v.position),
                    );
                }
            }
        }
        if collect_mesh_draws && let Some(cache) = pose_mesh_cache {
            cache.insert(
                cache_key.clone(),
                cached_draws_complete.then_some(cached_draws),
            );
        }
        any.then_some((bmin, bmax, exact))
    }

    #[allow(clippy::too_many_arguments)]
    fn ray_entity_mesh(
        &self,
        idx: usize,
        origin: [f32; 3],
        dir: [f32; 3],
        max_dist: f32,
        world: &Matrix,
        reg: &Scene3dAssetRegistry,
        pose_mesh_cache: &mut CompactKeyHashMap<
            SpatialPoseCacheKey,
            Option<Vec<CachedRayMeshDraw>>,
        >,
        remaining_deform_verts: &mut usize,
    ) -> MeshNarrowPhase {
        let mut best: Option<(f32, [f32; 3])> = None;
        let mut best_t = max_dist;
        match self.source[idx] {
            EntityGeometrySource::Mesh(mh) if self.mesh_alive(mh) => {
                let mesh = &self.meshes[mh.slot as usize].mesh;
                let tris = mesh.indices.len() / 3;
                if tris == 0 || tris > MAX_SCENE3D_MESH_COLLIDER_TRIANGLES {
                    return MeshNarrowPhase::Unavailable;
                }
                for tri in mesh.indices.chunks_exact(3) {
                    let v0 =
                        model_math::transform_point(world, mesh.vertices[tri[0] as usize].position);
                    let v1 =
                        model_math::transform_point(world, mesh.vertices[tri[1] as usize].position);
                    let v2 =
                        model_math::transform_point(world, mesh.vertices[tri[2] as usize].position);
                    if let Some((t, n)) = spatial::ray_triangle_mt(origin, dir, v0, v1, v2, best_t)
                    {
                        best_t = t;
                        best = Some((t, n));
                    }
                }
            }
            EntityGeometrySource::Model {
                asset_id,
                normalize,
            } => {
                let Some(asset) = reg.models_by_id.get(&asset_id) else {
                    return MeshNarrowPhase::Unavailable;
                };
                let total_tris: usize = asset
                    .baked
                    .draws
                    .iter()
                    .filter_map(|d| asset.baked.meshes.get(d.mesh_index))
                    .map(|m| m.indices.len() / 3)
                    .sum();
                if total_tris == 0 || total_tris > MAX_SCENE3D_MESH_COLLIDER_TRIANGLES {
                    return MeshNarrowPhase::Unavailable;
                }
                let base_xform = if normalize {
                    model_math::multiply(world, &asset.baked.normalization_matrix())
                } else {
                    *world
                };
                if let Some(anim) = self.anim_state[idx].as_ref() {
                    let fallback_draws = self
                        .deform_fallback_draws
                        .get(idx)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]);
                    let key =
                        Self::spatial_pose_cache_key(asset_id, normalize, anim, fallback_draws);
                    if !pose_mesh_cache.contains_key(&key) {
                        let built = (|| {
                            let p = evaluate_entity_pose(&asset.model, anim);
                            let worlds = asset.model.world_matrices(&p.locals);
                            let has_skin = asset.baked.draws.iter().any(|d| d.skin.is_some());
                            let skins: Vec<Vec<Matrix>> = if has_skin {
                                (0..asset.model.skins.len())
                                    .map(|si| skin_matrices(&asset.model, si, &worlds))
                                    .collect()
                            } else {
                                Vec::new()
                            };
                            let mut draws = Vec::with_capacity(asset.baked.draws.len());
                            for (draw_idx, draw) in asset.baked.draws.iter().enumerate() {
                                let Some(mesh) = asset.baked.meshes.get(draw.mesh_index) else {
                                    continue;
                                };
                                let vcount = mesh.vertices.len();
                                let prim_allow_deform =
                                    fallback_draws.binary_search(&draw_idx).is_err()
                                        && vcount <= MAX_BAKED_VERTICES;
                                let prim_morphs =
                                    p.weights.get(draw.node).map(Vec::as_slice).unwrap_or(&[]);
                                if let Some(skin_idx) = draw.skin {
                                    if prim_allow_deform
                                        && let Some(mats) = skins.get(skin_idx)
                                        && let Some(prim) = asset
                                            .model
                                            .meshes
                                            .get(mesh.mesh)
                                            .and_then(|mm| mm.primitives.get(mesh.primitive))
                                    {
                                        if *remaining_deform_verts < vcount {
                                            return None;
                                        }
                                        if let Ok((verts, indices, _)) = bake_primitive_deformed(
                                            prim,
                                            (!prim_morphs.is_empty()).then_some(prim_morphs),
                                            Some(mats.as_slice()),
                                            MAX_BAKED_VERTICES,
                                            MAX_BAKED_INDICES,
                                        ) {
                                            *remaining_deform_verts -= vcount;
                                            draws.push(CachedRayMeshDraw::Deformed {
                                                positions: verts
                                                    .into_iter()
                                                    .map(|v| v.position)
                                                    .collect(),
                                                indices,
                                                local_xform: model_math::IDENTITY,
                                            });
                                            continue;
                                        }
                                    }
                                    // Budget fallback for skinned draw already in rest pose.
                                    draws.push(CachedRayMeshDraw::Rest {
                                        mesh_index: draw.mesh_index,
                                        local_xform: model_math::IDENTITY,
                                    });
                                } else {
                                    let nw = worlds.get(draw.node).copied().unwrap_or(draw.world);
                                    let rest_weights = asset.model.rest_morph_weights(draw.node);
                                    let needs_morph = prim_allow_deform
                                        && prim_morphs != rest_weights.as_slice()
                                        && asset
                                            .model
                                            .meshes
                                            .get(mesh.mesh)
                                            .and_then(|mm| mm.primitives.get(mesh.primitive))
                                            .is_some_and(|prim| !prim.morph_targets.is_empty());
                                    if needs_morph
                                        && let Some(prim) = asset
                                            .model
                                            .meshes
                                            .get(mesh.mesh)
                                            .and_then(|mm| mm.primitives.get(mesh.primitive))
                                    {
                                        if *remaining_deform_verts < vcount {
                                            return None;
                                        }
                                        if let Ok((verts, indices, _)) = bake_primitive_deformed(
                                            prim,
                                            (!prim_morphs.is_empty()).then_some(prim_morphs),
                                            None,
                                            MAX_BAKED_VERTICES,
                                            MAX_BAKED_INDICES,
                                        ) {
                                            *remaining_deform_verts -= vcount;
                                            draws.push(CachedRayMeshDraw::Deformed {
                                                positions: verts
                                                    .into_iter()
                                                    .map(|v| v.position)
                                                    .collect(),
                                                indices,
                                                local_xform: nw,
                                            });
                                            continue;
                                        }
                                    }
                                    draws.push(CachedRayMeshDraw::Rest {
                                        mesh_index: draw.mesh_index,
                                        local_xform: nw,
                                    });
                                }
                            }
                            Some(draws)
                        })();
                        pose_mesh_cache.insert(key.clone(), built);
                    }
                    let Some(draws) = pose_mesh_cache.get(&key).and_then(Option::as_ref) else {
                        return MeshNarrowPhase::Unavailable;
                    };
                    for draw in draws {
                        match draw {
                            CachedRayMeshDraw::Deformed {
                                positions,
                                indices,
                                local_xform,
                            } => {
                                let m = model_math::multiply(&base_xform, local_xform);
                                for tri in indices.chunks_exact(3) {
                                    let v0 =
                                        model_math::transform_point(&m, positions[tri[0] as usize]);
                                    let v1 =
                                        model_math::transform_point(&m, positions[tri[1] as usize]);
                                    let v2 =
                                        model_math::transform_point(&m, positions[tri[2] as usize]);
                                    if let Some((t, n)) =
                                        spatial::ray_triangle_mt(origin, dir, v0, v1, v2, best_t)
                                    {
                                        best_t = t;
                                        best = Some((t, n));
                                    }
                                }
                            }
                            CachedRayMeshDraw::Rest {
                                mesh_index,
                                local_xform,
                            } => {
                                let Some(mesh) = asset.baked.meshes.get(*mesh_index) else {
                                    continue;
                                };
                                let m = model_math::multiply(&base_xform, local_xform);
                                for tri in mesh.indices.chunks_exact(3) {
                                    let v0 = model_math::transform_point(
                                        &m,
                                        mesh.vertices[tri[0] as usize].position,
                                    );
                                    let v1 = model_math::transform_point(
                                        &m,
                                        mesh.vertices[tri[1] as usize].position,
                                    );
                                    let v2 = model_math::transform_point(
                                        &m,
                                        mesh.vertices[tri[2] as usize].position,
                                    );
                                    if let Some((t, n)) =
                                        spatial::ray_triangle_mt(origin, dir, v0, v1, v2, best_t)
                                    {
                                        best_t = t;
                                        best = Some((t, n));
                                    }
                                }
                            }
                        }
                    }
                } else {
                    for draw in &asset.baked.draws {
                        let Some(mesh) = asset.baked.meshes.get(draw.mesh_index) else {
                            continue;
                        };
                        let m = model_math::multiply(&base_xform, &draw.world);
                        for tri in mesh.indices.chunks_exact(3) {
                            let v0 = model_math::transform_point(
                                &m,
                                mesh.vertices[tri[0] as usize].position,
                            );
                            let v1 = model_math::transform_point(
                                &m,
                                mesh.vertices[tri[1] as usize].position,
                            );
                            let v2 = model_math::transform_point(
                                &m,
                                mesh.vertices[tri[2] as usize].position,
                            );
                            if let Some((t, n)) =
                                spatial::ray_triangle_mt(origin, dir, v0, v1, v2, best_t)
                            {
                                best_t = t;
                                best = Some((t, n));
                            }
                        }
                    }
                }
            }
            _ => return MeshNarrowPhase::Unavailable,
        }
        match best {
            Some((t, n)) => MeshNarrowPhase::Hit(t, n),
            None => MeshNarrowPhase::Miss,
        }
    }

    pub fn overlap_sphere(
        &mut self,
        center: [f32; 3],
        radius: f32,
        layer_mask: u32,
    ) -> Vec<Entity3dHandle> {
        if !center.iter().all(|v| v.is_finite()) || !radius.is_finite() || radius < 0.0 {
            return Vec::new();
        }
        self.update_world_transforms();
        let reg_rc = Rc::clone(&self.registry);
        let reg = reg_rc.borrow();
        let mut out = Vec::new();
        let mut pose_bounds_cache: CompactKeyHashMap<
            SpatialPoseCacheKey,
            ([f32; 3], [f32; 3], bool),
        > = CompactKeyHashMap::new();
        let mut remaining_deform_verts = MAX_SCENE3D_SPATIAL_QUERY_DEFORM_VERTICES;
        for i in 0..self.alive.len() {
            if !self.alive[i]
                || !self.visible[i]
                || self.collider[i] == ColliderKind::None
                || (self.layer_mask[i] & layer_mask) == 0
                || matches!(self.source[i], EntityGeometrySource::Mesh(mh) if !self.mesh_alive(mh))
            {
                continue;
            }
            let (wmin, wmax) = self.ensure_entity_world_aabb_budgeted(
                i,
                &reg,
                &mut pose_bounds_cache,
                None,
                &mut remaining_deform_verts,
            );
            let overlaps = if self.collider[i] == ColliderKind::Sphere {
                let ec = [
                    (wmin[0] + wmax[0]) * 0.5,
                    (wmin[1] + wmax[1]) * 0.5,
                    (wmin[2] + wmax[2]) * 0.5,
                ];
                let ext = [
                    (wmax[0] - wmin[0]) * 0.5,
                    (wmax[1] - wmin[1]) * 0.5,
                    (wmax[2] - wmin[2]) * 0.5,
                ];
                let er = (ext[0] * ext[0] + ext[1] * ext[1] + ext[2] * ext[2]).sqrt();
                let dx = center[0] - ec[0];
                let dy = center[1] - ec[1];
                let dz = center[2] - ec[2];
                let rsum = radius + er;
                dx * dx + dy * dy + dz * dz <= rsum * rsum
            } else {
                spatial::sphere_aabb_overlap(center, radius, wmin, wmax)
            };
            if overlaps {
                out.push(Entity3dHandle {
                    slot: i as u32,
                    generation: self.generation[i],
                });
                if out.len() >= MAX_SCENE3D_OVERLAP_RESULTS {
                    break;
                }
            }
        }
        out
    }

    pub fn overlap_aabb(
        &mut self,
        min_v: [f32; 3],
        max_v: [f32; 3],
        layer_mask: u32,
    ) -> Vec<Entity3dHandle> {
        if !min_v.iter().all(|v| v.is_finite()) || !max_v.iter().all(|v| v.is_finite()) {
            return Vec::new();
        }
        self.update_world_transforms();
        let reg_rc = Rc::clone(&self.registry);
        let reg = reg_rc.borrow();
        let mut out = Vec::new();
        let mut pose_bounds_cache: CompactKeyHashMap<
            SpatialPoseCacheKey,
            ([f32; 3], [f32; 3], bool),
        > = CompactKeyHashMap::new();
        let mut remaining_deform_verts = MAX_SCENE3D_SPATIAL_QUERY_DEFORM_VERTICES;
        for i in 0..self.alive.len() {
            if !self.alive[i]
                || !self.visible[i]
                || self.collider[i] == ColliderKind::None
                || (self.layer_mask[i] & layer_mask) == 0
                || matches!(self.source[i], EntityGeometrySource::Mesh(mh) if !self.mesh_alive(mh))
            {
                continue;
            }
            let (wmin, wmax) = self.ensure_entity_world_aabb_budgeted(
                i,
                &reg,
                &mut pose_bounds_cache,
                None,
                &mut remaining_deform_verts,
            );
            let overlaps = if self.collider[i] == ColliderKind::Sphere {
                let ec = [
                    (wmin[0] + wmax[0]) * 0.5,
                    (wmin[1] + wmax[1]) * 0.5,
                    (wmin[2] + wmax[2]) * 0.5,
                ];
                let ext = [
                    (wmax[0] - wmin[0]) * 0.5,
                    (wmax[1] - wmin[1]) * 0.5,
                    (wmax[2] - wmin[2]) * 0.5,
                ];
                let er = (ext[0] * ext[0] + ext[1] * ext[1] + ext[2] * ext[2]).sqrt();
                spatial::sphere_aabb_overlap(ec, er, min_v, max_v)
            } else {
                spatial::aabb_overlap(min_v, max_v, wmin, wmax)
            };
            if overlaps {
                out.push(Entity3dHandle {
                    slot: i as u32,
                    generation: self.generation[i],
                });
                if out.len() >= MAX_SCENE3D_OVERLAP_RESULTS {
                    break;
                }
            }
        }
        out
    }

    /// Clears any active crossfade on entity slot `i`, reclaiming any retained
    /// interrupted-crossfade snapshot bytes from [`Self::total_crossfade_snapshot_bytes`].
    pub(crate) fn clear_entity_crossfade(&mut self, i: usize) {
        if let Some(anim) = self.anim_state.get_mut(i).and_then(Option::as_mut)
            && let Some(cf) = anim.crossfade.take()
            && let CrossfadeFrom::Snapshot { bytes, .. } = cf.from
        {
            self.total_crossfade_snapshot_bytes =
                self.total_crossfade_snapshot_bytes.saturating_sub(bytes);
        }
    }

    /// Smoothly crossfades an entity from its current clip/blended pose (or rest
    /// pose) into `selector` over `duration` seconds. Non-positive or non-finite
    /// `duration` behaves identically to an immediate `playClip`.
    pub fn crossfade_clip(
        &mut self,
        handle: Entity3dHandle,
        selector: ClipSelector<'_>,
        duration: f32,
        opts: CrossfadeClipOptions,
    ) {
        if !self.entity_alive(handle) {
            return;
        }
        let i = handle.slot as usize;
        let speed = if opts.speed.is_finite() {
            opts.speed
        } else {
            1.0
        };
        let start_time = if opts.start_time.is_finite() {
            opts.start_time.max(0.0)
        } else {
            0.0
        };
        let owned_selector = match selector {
            ClipSelector::Name(name) => OwnedClipSelector::Name(name.to_owned()),
            ClipSelector::Index(idx) => OwnedClipSelector::Index(idx),
        };
        let existing_snap_bytes = self.anim_state[i]
            .as_ref()
            .and_then(|a| a.crossfade.as_ref())
            .map_or(0, |cf| match cf.from {
                CrossfadeFrom::Snapshot { bytes, .. } => bytes,
                _ => 0,
            });
        let (clip_index, snapshot_pose) = match self.source[i] {
            EntityGeometrySource::Model { asset_id, .. } => {
                let reg = self.registry.borrow();
                if let Some(asset) = reg.models_by_id.get(&asset_id) {
                    let ci = owned_selector.resolve(&asset.model);
                    let snap = if duration.is_finite()
                        && duration > 0.0
                        && ci.is_some()
                        && let Some(prev) = self.anim_state[i].as_ref()
                        && prev.crossfade.is_some()
                    {
                        let estimated = estimate_model_snapshot_bytes(&asset.model);
                        let projected = self
                            .total_crossfade_snapshot_bytes
                            .saturating_sub(existing_snap_bytes)
                            .saturating_add(estimated);
                        if projected <= MAX_SCENE3D_CROSSFADE_SNAPSHOT_BYTES {
                            let pose_snap = evaluate_entity_clip_pose(&asset.model, prev);
                            let actual_bytes = sampled_pose_bytes(&pose_snap);
                            let actual_projected = self
                                .total_crossfade_snapshot_bytes
                                .saturating_sub(existing_snap_bytes)
                                .saturating_add(actual_bytes);
                            (actual_projected <= MAX_SCENE3D_CROSSFADE_SNAPSHOT_BYTES)
                                .then_some((pose_snap, actual_bytes))
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    (ci, snap)
                } else {
                    (None, None)
                }
            }
            _ => (None, None),
        };

        if !duration.is_finite() || duration <= 0.0 || clip_index.is_none() {
            self.clear_entity_crossfade(i);
            let existing = self.anim_state[i].get_or_insert_with(EntityAnimState::default);
            existing.clip_selector = Some(owned_selector);
            existing.clip_index = clip_index;
            existing.time = start_time;
            existing.speed = speed;
            existing.looping = opts.looping;
            existing.playing = clip_index.is_some();
            self.dirty_world[i] = true;
            self.anim_bounds_dirty[i] = true;
            self.dirty_transforms = true;
            self.dirty_render = true;
            return;
        }

        let from = if let Some((pose_snap, bytes)) = snapshot_pose {
            self.clear_entity_crossfade(i);
            self.total_crossfade_snapshot_bytes =
                self.total_crossfade_snapshot_bytes.saturating_add(bytes);
            let snapshot_id = self.next_crossfade_snapshot_id.max(1);
            self.next_crossfade_snapshot_id = snapshot_id.wrapping_add(1).max(1);
            CrossfadeFrom::Snapshot {
                snapshot_id,
                pose: pose_snap,
                bytes,
            }
        } else {
            // Either starting from a single clip/rest pose, OR snapshot budget would
            // be exceeded during interruption: fall back deterministically to the
            // dominant non-snapshot source clip (zero extra heap retention).
            let prev_cf = self.anim_state[i]
                .as_mut()
                .and_then(|a| a.crossfade.take());
            if let Some(cf) = prev_cf {
                let alpha = cf.alpha();
                if let CrossfadeFrom::Snapshot { bytes, .. } = cf.from {
                    self.total_crossfade_snapshot_bytes =
                        self.total_crossfade_snapshot_bytes.saturating_sub(bytes);
                }
                if alpha < 0.5 && !matches!(cf.from, CrossfadeFrom::Snapshot { .. }) {
                    cf.from
                } else if let Some(prev) = self.anim_state[i].as_ref()
                    && prev.clip_index.is_some()
                {
                    CrossfadeFrom::Clip {
                        clip_selector: prev.clip_selector.clone(),
                        clip_index: prev.clip_index,
                        time: prev.time,
                        speed: prev.speed,
                        looping: prev.looping,
                        playing: prev.playing,
                    }
                } else {
                    CrossfadeFrom::Rest
                }
            } else if let Some(prev) = self.anim_state[i].as_ref()
                && prev.clip_index.is_some()
            {
                CrossfadeFrom::Clip {
                    clip_selector: prev.clip_selector.clone(),
                    clip_index: prev.clip_index,
                    time: prev.time,
                    speed: prev.speed,
                    looping: prev.looping,
                    playing: prev.playing,
                }
            } else {
                CrossfadeFrom::Rest
            }
        };

        let existing = self.anim_state[i].get_or_insert_with(EntityAnimState::default);
        existing.clip_selector = Some(owned_selector);
        existing.clip_index = clip_index;
        existing.time = start_time;
        existing.speed = speed;
        existing.looping = opts.looping;
        existing.playing = true;
        existing.crossfade = Some(CrossfadeState {
            from,
            elapsed: 0.0,
            duration,
            easing: opts.easing,
            paused: false,
        });
        self.dirty_world[i] = true;
        self.anim_bounds_dirty[i] = true;
        self.dirty_transforms = true;
        self.dirty_render = true;
    }

    /// Sets a local bone rotation override (either absolute replacement or
    /// weighted additive delta layered on top of the active clip pose).
    pub fn set_bone_override(
        &mut self,
        handle: Entity3dHandle,
        bone: BoneQuery<'_>,
        rotation: Quat,
        mode: nux_model3d::BoneOverrideMode,
        weight: f32,
    ) {
        if !self.entity_alive(handle) || !weight.is_finite() {
            return;
        }
        let Some(norm_rot) = quat::try_normalize(rotation) else {
            return;
        };
        let clamped_weight = weight.clamp(0.0, 1.0);
        let i = handle.slot as usize;
        let owned_selector = match bone {
            BoneQuery::Name(name) => OwnedBoneSelector::Name(name.to_owned()),
            BoneQuery::Index(idx) => OwnedBoneSelector::Index(idx),
        };
        let resolved_node = match self.source[i] {
            EntityGeometrySource::Model { asset_id, .. } => {
                let reg = self.registry.borrow();
                reg.models_by_id
                    .get(&asset_id)
                    .and_then(|a| owned_selector.resolve(&a.model))
            }
            _ => None,
        };
        let Some(ni) = resolved_node else {
            return;
        };
        let ov = nux_model3d::BoneRotationOverride {
            node: ni,
            rotation: norm_rot,
            mode,
            weight: clamped_weight,
        };
        let saved = SavedBoneOverride {
            selector: owned_selector.clone(),
            resolved_node: Some(ni),
            rotation: norm_rot,
            mode,
            weight: clamped_weight,
        };
        let anim = self.anim_state[i].get_or_insert_with(EntityAnimState::default);
        if let Some(slot) = anim.bone_overrides.iter_mut().find(|o| o.node == ni) {
            *slot = ov;
        } else {
            anim.bone_overrides.push(ov);
        }
        // Remove any prior saved selector currently aliasing the same node index
        // in O(1) integer comparison (zero skeleton re-scans).
        anim.saved_bone_overrides
            .retain(|entry| entry.selector != owned_selector && entry.resolved_node != Some(ni));
        anim.saved_bone_overrides.push(saved);
        self.dirty_world[i] = true;
        self.anim_bounds_dirty[i] = true;
        self.dirty_transforms = true;
        self.dirty_render = true;
    }

    /// Clears a single bone override (absolute or additive) or all bone overrides
    /// when `bone` is `None`.
    pub fn clear_bone_override(&mut self, handle: Entity3dHandle, bone: Option<BoneQuery<'_>>) {
        if !self.entity_alive(handle) {
            return;
        }
        let i = handle.slot as usize;
        let Some(bone_query) = bone else {
            if let Some(anim) = self.anim_state[i].as_mut() {
                anim.bone_overrides.clear();
                anim.saved_bone_overrides.clear();
                self.dirty_world[i] = true;
                self.anim_bounds_dirty[i] = true;
                self.dirty_transforms = true;
                self.dirty_render = true;
            }
            return;
        };
        let query_selector = match bone_query {
            BoneQuery::Name(name) => OwnedBoneSelector::Name(name.to_owned()),
            BoneQuery::Index(idx) => OwnedBoneSelector::Index(idx),
        };
        let ni_opt = match self.source[i] {
            EntityGeometrySource::Model { asset_id, .. } => {
                let reg = self.registry.borrow();
                reg.models_by_id
                    .get(&asset_id)
                    .and_then(|a| query_selector.resolve(&a.model))
            }
            _ => None,
        };
        if let Some(anim) = self.anim_state[i].as_mut() {
            if let Some(ni) = ni_opt {
                anim.bone_overrides.retain(|o| o.node != ni);
                anim.saved_bone_overrides.retain(|entry| {
                    entry.selector != query_selector && entry.resolved_node != Some(ni)
                });
            } else {
                anim.saved_bone_overrides
                    .retain(|entry| entry.selector != query_selector);
            }
            self.dirty_world[i] = true;
            self.anim_bounds_dirty[i] = true;
            self.dirty_transforms = true;
            self.dirty_render = true;
        }
    }

    /// Clears a single morph target override (0-based index or name) or all morph
    /// overrides when `target` is `None`.
    pub fn clear_morph_weight(
        &mut self,
        handle: Entity3dHandle,
        target: Option<MorphClearTarget<'_>>,
    ) {
        if !self.entity_alive(handle) {
            return;
        }
        let i = handle.slot as usize;
        let Some(anim) = self.anim_state[i].as_mut() else {
            return;
        };
        match target {
            None => anim.morph_overrides.clear(),
            Some(MorphClearTarget::Index(idx)) => {
                anim.morph_overrides.retain(
                    |ov| !matches!(ov, nux_model3d::MorphWeightOverride::Index(k, _) if *k == idx),
                );
            }
            Some(MorphClearTarget::Name(name)) => {
                anim.morph_overrides.retain(
                    |ov| !matches!(ov, nux_model3d::MorphWeightOverride::Named(n, _) if n == name),
                );
            }
        }
        self.dirty_world[i] = true;
        self.anim_bounds_dirty[i] = true;
        self.dirty_transforms = true;
        self.dirty_render = true;
    }

    /// Evaluates the up-to-date world-space `(position, rotation)` of `bone` on
    /// `handle`, composing entity hierarchy world transform, optional model
    /// normalization matrix, and the bone's evaluated model-space global matrix
    /// (including active clip/crossfade + absolute/additive bone overrides).
    /// Returns `None` if the entity is dead, has no model/skeleton, or the bone
    /// does not exist.
    pub fn bone_world_transform(
        &mut self,
        handle: Entity3dHandle,
        bone: BoneQuery<'_>,
    ) -> Option<([f32; 3], Quat)> {
        if !self.entity_alive(handle) {
            return None;
        }
        self.update_world_transforms();
        let i = handle.slot as usize;
        let EntityGeometrySource::Model {
            asset_id,
            normalize,
        } = self.source[i]
        else {
            return None;
        };
        let reg = self.registry.borrow();
        let asset = reg.models_by_id.get(&asset_id)?;
        let node_idx = match bone {
            BoneQuery::Name(name) => asset.model.find_bone_node_by_name(name)?,
            BoneQuery::Index(idx) => asset.model.joint_node_at(idx)?,
        };
        let locals = match self.anim_state[i].as_ref() {
            Some(anim) => evaluate_entity_pose_locals(&asset.model, anim),
            None => asset.model.rest_locals(),
        };
        let mut chain = Vec::with_capacity(16);
        let mut cur = Some(node_idx);
        while let Some(ni) = cur {
            if chain.len() >= asset.model.nodes.len() {
                break;
            }
            chain.push(ni);
            cur = asset.model.nodes.get(ni).and_then(|n| n.parent);
        }
        let mut bone_model_world = model_math::IDENTITY;
        for &ni in chain.iter().rev() {
            let local = locals.get(ni).copied().unwrap_or(model_math::IDENTITY);
            bone_model_world = model_math::multiply(&bone_model_world, &local);
        }
        let entity_world = self.world_matrix[i];
        let base_world = if normalize {
            model_math::multiply(&entity_world, &asset.baked.normalization_matrix())
        } else {
            entity_world
        };
        let bone_world = model_math::multiply(&base_world, &bone_model_world);
        let pos = [bone_world[12], bone_world[13], bone_world[14]];
        if !pos.iter().all(|v| v.is_finite()) {
            return None;
        }
        let rot = quat::from_matrix(&bone_world);
        Some((pos, rot))
    }

    pub fn has_playing_clips(&self) -> bool {
        let reg = self.registry.borrow();
        for i in 0..self.alive.len() {
            if self.alive[i]
                && self.visible[i]
                && let Some(anim) = self.anim_state[i].as_ref()
                && let EntityGeometrySource::Model { asset_id, .. } = self.source[i]
                && let Some(asset) = reg.models_by_id.get(&asset_id)
            {
                if anim
                    .crossfade
                    .as_ref()
                    .is_some_and(|cf| !cf.paused && cf.duration.is_finite() && cf.duration > 0.0)
                {
                    return true;
                }
                if anim.playing && anim.speed.is_finite() && anim.speed != 0.0 {
                    let duration = anim
                        .clip_index
                        .and_then(|ci| asset.model.animations.get(ci))
                        .map(|c| c.duration)
                        .unwrap_or(0.0);
                    if duration > 1e-6 {
                        return true;
                    }
                }
            }
        }
        false
    }

    pub fn has_time_dependent_material(&self) -> bool {
        self.has_time_dependent_material_with_gpu(None)
    }

    pub(crate) fn has_time_dependent_material_with_gpu(
        &self,
        gpu: Option<(&Scene3dGpuCache, u32)>,
    ) -> bool {
        if !self.materials.iter().any(|m| m.alive && m.uses_time) {
            return false;
        }
        let reg = self.registry.borrow();
        let mat_uses_time = |mh: Material3dHandle| -> bool {
            self.material_renderable_with_gpu(mh, gpu) && self.materials[mh.slot as usize].uses_time
        };
        let mat_uses_time_instanced = |mh: Material3dHandle| -> bool {
            self.material_renderable_instanced_with_gpu(mh, gpu)
                && self.materials[mh.slot as usize].uses_time
        };
        for i in 0..self.alive.len() {
            if !self.alive[i] || !self.visible[i] {
                continue;
            }
            match self.source[i] {
                EntityGeometrySource::Empty => {}
                EntityGeometrySource::Mesh(mh) if self.mesh_alive(mh) => {
                    if self.default_material[i].is_some_and(mat_uses_time) {
                        return true;
                    }
                }
                EntityGeometrySource::Model { asset_id, .. } => {
                    let has_any_time_override = self.default_material[i].is_some_and(mat_uses_time)
                        || self.slot_materials[i].values().copied().any(mat_uses_time);
                    if !has_any_time_override {
                        continue;
                    }
                    let Some(asset) = reg.models_by_id.get(&asset_id) else {
                        continue;
                    };
                    for (draw_idx, draw) in asset.baked.draws.iter().enumerate() {
                        let prim_material_idx = asset
                            .baked
                            .meshes
                            .get(draw.mesh_index)
                            .and_then(|bm| {
                                asset
                                    .model
                                    .meshes
                                    .get(bm.mesh)?
                                    .primitives
                                    .get(bm.primitive)
                            })
                            .and_then(|p| p.material)
                            .or_else(|| {
                                asset.model.draws.get(draw_idx).and_then(|md| {
                                    asset
                                        .model
                                        .meshes
                                        .get(md.mesh)?
                                        .primitives
                                        .get(md.primitive)?
                                        .material
                                })
                            });
                        let effective_slot_idx = prim_material_idx
                            .or_else(|| asset.model.materials.is_empty().then_some(0));
                        let effective = effective_slot_idx
                            .and_then(|mi| self.slot_materials[i].get(&mi).copied())
                            .filter(|&m| self.material_renderable_with_gpu(m, gpu))
                            .or_else(|| {
                                self.default_material[i]
                                    .filter(|&m| self.material_renderable_with_gpu(m, gpu))
                            });
                        if effective.is_some_and(mat_uses_time) {
                            return true;
                        }
                    }
                }
                _ => {}
            }
        }
        for b in &self.batches {
            if !b.alive || !b.visible || b.active_count == 0 {
                continue;
            }
            let has_drawable_geom = match b.source {
                EntityGeometrySource::Empty => false,
                EntityGeometrySource::Mesh(mh) => self.mesh_alive(mh),
                EntityGeometrySource::Model { asset_id, .. } => reg
                    .models_by_id
                    .get(&asset_id)
                    .is_some_and(|a| !a.baked.draws.is_empty()),
            };
            if has_drawable_geom && b.material.is_some_and(mat_uses_time_instanced) {
                return true;
            }
        }
        false
    }

    pub fn advance_clips(&mut self, dt: f32) -> bool {
        if !dt.is_finite() || dt <= 0.0 {
            return false;
        }
        let reg = self.registry.borrow();
        let mut any = false;
        for i in 0..self.alive.len() {
            if !self.alive[i] || !self.visible[i] {
                continue;
            }
            let Some(anim) = self.anim_state[i].as_mut() else {
                continue;
            };
            let EntityGeometrySource::Model { asset_id, .. } = self.source[i] else {
                continue;
            };
            let Some(asset) = reg.models_by_id.get(&asset_id) else {
                continue;
            };
            let mut entity_changed = false;

            if anim.playing && anim.speed.is_finite() && anim.speed != 0.0 {
                let duration = anim
                    .clip_index
                    .and_then(|ci| asset.model.animations.get(ci))
                    .map(|c| c.duration)
                    .unwrap_or(0.0);
                if advance_clip_clock(
                    &mut anim.time,
                    &mut anim.playing,
                    anim.speed,
                    anim.looping,
                    duration,
                    dt,
                ) {
                    entity_changed = true;
                }
            }

            let mut finish_crossfade = false;
            if let Some(cf) = anim.crossfade.as_mut()
                && !cf.paused
            {
                cf.elapsed += dt;
                if !cf.duration.is_finite() || cf.duration <= 0.0 || cf.elapsed >= cf.duration {
                    finish_crossfade = true;
                    entity_changed = true;
                } else {
                    if let CrossfadeFrom::Clip {
                        clip_index,
                        time,
                        speed,
                        looping,
                        playing,
                        ..
                    } = &mut cf.from
                        && *playing
                        && speed.is_finite()
                        && *speed != 0.0
                    {
                        let from_dur = clip_index
                            .and_then(|ci| asset.model.animations.get(ci))
                            .map(|c| c.duration)
                            .unwrap_or(0.0);
                        let _ = advance_clip_clock(time, playing, *speed, *looping, from_dur, dt);
                    }
                    entity_changed = true;
                }
            }
            if finish_crossfade
                && let Some(cf) = anim.crossfade.take()
                && let CrossfadeFrom::Snapshot { bytes, .. } = cf.from
            {
                self.total_crossfade_snapshot_bytes =
                    self.total_crossfade_snapshot_bytes.saturating_sub(bytes);
            }

            if entity_changed {
                self.dirty_world[i] = true;
                self.anim_bounds_dirty[i] = true;
                any = true;
            }
        }
        if any {
            self.dirty_transforms = true;
            self.dirty_render = true;
        }
        any
    }
}

enum MeshNarrowPhase {
    Hit(f32, [f32; 3]),
    Miss,
    Unavailable,
}

/// Statistics returned by [`Scene3dTable::advance`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Scene3dAdvanceStats {
    pub scenes_advanced: usize,
    pub owes_time: bool,
}

/// Execution mode for [`Scene3dTable::advance_inner`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Scene3dAdvanceMode {
    /// Normal frame advance: advances `elapsed_time`, glTF clips, and `advance(self, effective_dt)`.
    Frame,
    /// Intra-frame / post-layout settle: runs reactive callbacks and settles dirty
    /// (`needs_settle_advance == true`) controllers once at `dt = 0.0` without ticking
    /// untouched controllers or advancing clip clocks.
    SettleDirty,
    /// Timeline seek (`apply_linear_animation_at`): settles reactive `update(self)` /
    /// pixel-ratio resize / deferred triggers without running `advance(self, dt)`.
    ReactiveOnly,
}

#[derive(Clone, Debug)]
struct Scene3dScriptAsset {
    name: String,
    /// Original incoming payload bytes for fast unchanged-asset checks without
    /// spawning Luau probe VMs during unrelated asset syncs.
    raw_bytecode: Vec<u8>,
    /// Lazily decoded raw Luau bytecode, populated only when a `<scene3d>`
    /// controller actually instantiates this script.
    decoded_bytecode: Option<Vec<u8>>,
}

struct Scene3dInputSlot {
    alive: bool,
    owner: Scene3dId,
    name: String,
    value: ScriptInputValue,
    hidden_video: VideoId,
    /// Batch sequence counter when this slot was allocated, so initial mount
    /// trigger values set in the creation batch never spuriously fire while
    /// subsequent batches writing a trigger before init/wake DO queue cleanly.
    created_batch: u64,
}

struct Scene3dEventSlotEntry {
    alive: bool,
    owner: Scene3dId,
    name: String,
    payload_kind: u8,
}

#[derive(Default)]
struct CachedPrewarmBindingMasks {
    valid: bool,
    binding_rev: u64,
    alive_len: usize,
    batches_len: usize,
    materials_len: usize,
    batch_mask: u128,
    batch_overflow: CompactFastU64HashSet<u64>,
    entity_mask: u128,
    entity_overflow: CompactFastU64HashSet<u64>,
}

impl CachedPrewarmBindingMasks {
    #[inline]
    fn contains_batch(&self, slot: usize) -> bool {
        if let Some(bit) = u32::try_from(slot).ok().and_then(|s| 1u128.checked_shl(s)) {
            (self.batch_mask & bit) != 0
        } else {
            self.batch_overflow.contains(&(slot as u64))
        }
    }

    #[inline]
    fn contains_entity(&self, slot: usize) -> bool {
        if let Some(bit) = u32::try_from(slot).ok().and_then(|s| 1u128.checked_shl(s)) {
            (self.entity_mask & bit) != 0
        } else {
            self.entity_overflow.contains(&(slot as u64))
        }
    }

    fn refresh_if_needed(&mut self, w: &Scene3dWorld) {
        if self.valid
            && self.binding_rev == w.material_binding_revision
            && self.alive_len == w.alive.len()
            && self.batches_len == w.batches.len()
            && self.materials_len == w.materials.len()
        {
            return;
        }
        self.batch_mask = 0;
        self.batch_overflow.clear();
        self.entity_mask = 0;
        self.entity_overflow.clear();

        for b in &w.batches {
            if !b.alive {
                continue;
            }
            let Some(h) = b.material else {
                continue;
            };
            if !w.material_renderable(h) {
                continue;
            }
            let slot = h.slot as usize;
            if let Some(bit) = u32::try_from(slot).ok().and_then(|s| 1u128.checked_shl(s)) {
                self.batch_mask |= bit;
            } else {
                self.batch_overflow.insert(slot as u64);
            }
        }
        let has_any_batch_binding = self.batch_mask != 0 || !self.batch_overflow.is_empty();
        if has_any_batch_binding {
            let entity_mask = &mut self.entity_mask;
            let entity_overflow = &mut self.entity_overflow;
            let mut mark_entity_handle = |h: Material3dHandle| {
                if !w.material_renderable(h) {
                    return;
                }
                let slot = h.slot as usize;
                if let Some(bit) = u32::try_from(slot).ok().and_then(|s| 1u128.checked_shl(s)) {
                    *entity_mask |= bit;
                } else {
                    entity_overflow.insert(slot as u64);
                }
            };
            for (i, &alive) in w.alive.iter().enumerate() {
                if !alive {
                    continue;
                }
                if let Some(&Some(h)) = w.default_material.get(i) {
                    mark_entity_handle(h);
                }
                if let Some(slots) = w.slot_materials.get(i) {
                    for (_, &h) in slots.iter() {
                        mark_entity_handle(h);
                    }
                }
                if let Some(named) = w.named_slot_materials.get(i) {
                    for (_, &(_, h)) in named.iter() {
                        mark_entity_handle(h);
                    }
                }
            }
        }
        self.binding_rev = w.material_binding_revision;
        self.alive_len = w.alive.len();
        self.batches_len = w.batches.len();
        self.materials_len = w.materials.len();
        self.valid = true;
    }
}

pub struct Scene3dEntry {
    pub alive: bool,
    pub node: NodeIdx,
    pub owner_object_ref: Option<ObjectRef>,
    pub audio_owner_id: u64,
    pub haptic_owner_id: u64,
    pub name: String,
    pub script_asset_id: u32,
    pub script_asset_name: Option<String>,
    pub paused: bool,
    pub time_scale: f32,
    pub resolution_scale: f32,
    pub reduce_motion_policy: Scene3dReduceMotionPolicy,
    pub initialized: bool,
    pub init_failed: bool,
    pub waiting_models: Vec<ScriptAssetRef>,
    pub waiting_materials: Vec<ScriptAssetRef>,
    pub advance_wants_time: bool,
    pub(crate) needs_settle_advance: bool,
    pub inputs_dirty: bool,
    pub pixel_ratio_dirty: bool,
    pub pending_triggers: Vec<String>,
    pub inputs: SharedStringMap<ScriptInputValue>,
    pub slot_videos: SharedStringMap<VideoId>,
    /// Last rendered video frame `(image_identity, frame_revision)` tracked
    /// strictly for videos bound on rendered `owned_draws` materials.
    pub last_video_frames: SharedU64Map<VideoId, (Option<usize>, u64)>,
    /// Shared GPU cache custom-material failure generation observed when this
    /// surface last rendered cleanly, so lazy eviction in a sibling `<scene3d>`
    /// invalidates this cached canvas on its next draw.
    pub last_custom_material_failure_generation: u64,
    pub world: Rc<RefCell<Scene3dWorld>>,
    #[cfg(feature = "scripting-luau")]
    vm_state: Option<luau_bindings::Scene3dVmState>,
    pub surface: Scene3dSurfaceState,
    cached_prewarm_masks: CachedPrewarmBindingMasks,
    pub draw_count: u64,
    pub last_error: Option<ScriptError>,
}

impl Scene3dEntry {
    #[cfg(feature = "scripting-luau")]
    fn fail_runtime(&mut self, err: ScriptError) {
        self.last_error = Some(err);
        self.init_failed = true;
        self.advance_wants_time = false;
        self.needs_settle_advance = false;
        self.inputs_dirty = false;
        self.pending_triggers.clear();
    }

    fn release_surface_targets(&mut self) {
        self.surface.release_targets();
        let mut w = self.world.borrow_mut();
        for m in &mut w.meshes {
            m.gpu_uploaded = false;
        }
        w.evicted_gpu_mesh_ids.clear();
        for b in &mut w.batches {
            b.gpu_uploaded = false;
        }
        w.evicted_gpu_batch_ids.clear();
    }
}

/// Flat DOD table managing all `<scene3d>` nodes in a [`crate::Scene`].
pub struct Scene3dTable {
    registry: Rc<RefCell<Scene3dAssetRegistry>>,
    next_gpu_mesh_id: Rc<Cell<u64>>,
    contact_shadow_quad_vb: Vec<u8>,
    contact_shadow_quad_ib: Vec<u8>,
    contact_shadow_quad_indices: u32,
    contact_shadow_image: DecodedTextureImage,
    scripts: CompactU64HashMap<u32, Scene3dScriptAsset>,
    script_names: CompactStringU32Map<u32>,
    entries: Vec<Scene3dEntry>,
    free_entries: Vec<Scene3dId>,
    node_to_entry: CompactFastU64U32Map<NodeIdx, Scene3dId>,
    input_slots: Vec<Scene3dInputSlot>,
    free_input_slots: Vec<u32>,
    event_slots: Vec<Scene3dEventSlotEntry>,
    free_event_slots: Vec<u32>,
    gpu: Scene3dGpuCache,
    /// Packed `(u64::from(asset_id) << 12) | (u64::from(instanced) << 8) | (u64::from(blend_mode as u8) << 4) | u64::from(sample_count.min(15))`
    /// keys admitted to background prewarm (at either Speculative or Active
    /// priority) on `last_prewarm_ore`.
    prewarmed_materials: CompactFastU64HashSet<u64>,
    /// Subset of `prewarmed_materials` already admitted/promoted at `Active`
    /// priority, so speculative variants are promoted on first active use
    /// without re-compiling or being evicted by subsequent speculative work.
    prewarmed_active_materials: CompactFastU64HashSet<u64>,
    /// `true` once every registered shader's canonical `(default_blend, device_msaa)`
    /// variant has been admitted on `last_prewarm_ore` (O(1) steady-state skip).
    deferred_prewarm_done: bool,
    last_prewarm_ore: Option<WeakOreContextHandle>,
    step_budget: Rc<Cell<u64>>,
    batch_seq: u64,
    pixel_ratio: f32,
    reduced_motion: bool,
    deterministic_seed: Option<u64>,
    /// Active captured pointer gestures keyed by `pointer_id`:
    /// `pointer_id -> (scene3d_id, node, last_local_x, last_local_y)`.
    captured_pointers: CompactU64HashMap<i32, (Scene3dId, NodeIdx, f32, f32)>,
    /// Pointer IDs currently pressed (down), enabling `pointerMove` capture promotion
    /// without locking unpressed hover moves.
    active_pointers: CompactU64HashSet<i32>,
    /// Last delivered local position per `(pointer_id, Scene3dId)`, tracked
    /// independently of capture ownership so non-captured move/up receive real deltas.
    last_pointer_positions: CompactU64HashMap<(i32, Scene3dId), (f32, f32)>,
    pending_events: Vec<ScriptEventReport>,
    pending_event_bytes: usize,
    pending_audio: Vec<Scene3dAudioCommand>,
    pending_audio_bytes: usize,
    /// Mandatory stop commands produced by retiring/replacing/failing a controller.
    /// Kept separate from `pending_audio` so teardown cleanup never exhausts the live
    /// per-step audio command budget for surviving or replacement controllers.
    teardown_audio_stops: Vec<Scene3dAudioCommand>,
    pending_haptic_order: Vec<Scene3dId>,
    pending_haptics: CompactU64HashMap<Scene3dId, Vec<ScriptHapticRequest>>,
    stopped_haptic_owners: Vec<u64>,
    next_audio_owner_id: u64,
    /// Audio clip paths previously published to the host as playing per controller owner ID,
    /// bounded per owner so tearing down or replacing a controller stops every active clip.
    published_audio: CompactU64HashMap<u64, VecDeque<String>>,
    #[cfg(feature = "scripting-luau")]
    audio_installer: Option<Rc<dyn crate::audio::ExternalAudioProcessorInstaller>>,
    pub(crate) flush_ore_before_draw: bool,
}

impl Scene3dTable {
    pub fn new() -> Self {
        Self::new_with_shared_gpu_assets(SharedModel3dAssetCache::default())
    }

    pub fn new_with_shared_gpu_assets(shared_assets: SharedModel3dAssetCache) -> Self {
        let (cs_verts, cs_idxs, _) = contact_shadow_quad([-0.5, 0.0, -0.5], [0.5, 0.0, 0.5]);
        let mut cs_vb = Vec::with_capacity(cs_verts.len() * PbrVertex::STRIDE_BYTES);
        for v in &cs_verts {
            // Keep unit quad at y=0 and unit [-0.5, 0.5] XZ extent (undo contact_shadow_quad's 1.45x padding and -0.003 y offset so entity model matrix controls exact placement/footprint).
            let mut uv_vert = *v;
            uv_vert.position[0] = if v.uv[0] < 0.5 { -0.5 } else { 0.5 };
            uv_vert.position[1] = 0.0;
            uv_vert.position[2] = if v.uv[1] < 0.5 { -0.5 } else { 0.5 };
            cs_vb.extend_from_slice(&uv_vert.to_le_bytes());
        }
        let mut cs_ib = Vec::with_capacity(cs_idxs.len() * 4);
        for &idx in &cs_idxs {
            cs_ib.extend_from_slice(&idx.to_le_bytes());
        }
        Self {
            registry: Rc::new(RefCell::new(Scene3dAssetRegistry::default())),
            next_gpu_mesh_id: Rc::new(Cell::new(1)),
            contact_shadow_quad_vb: cs_vb,
            contact_shadow_quad_ib: cs_ib,
            contact_shadow_quad_indices: cs_idxs.len() as u32,
            contact_shadow_image: contact_shadow_texture_rgba(),
            scripts: CompactU64HashMap::new(),
            script_names: CompactStringU32Map::new(),
            entries: Vec::new(),
            free_entries: Vec::new(),
            node_to_entry: CompactFastU64U32Map::new(),
            input_slots: Vec::new(),
            free_input_slots: Vec::new(),
            event_slots: Vec::new(),
            free_event_slots: Vec::new(),
            gpu: Scene3dGpuCache::new_with_shared_assets(shared_assets),
            prewarmed_materials: CompactFastU64HashSet::new(),
            prewarmed_active_materials: CompactFastU64HashSet::new(),
            deferred_prewarm_done: false,
            last_prewarm_ore: None,
            step_budget: Rc::new(Cell::new(DEFAULT_SCRIPT_STEP_BUDGET)),
            batch_seq: 0,
            pixel_ratio: 1.0,
            reduced_motion: false,
            deterministic_seed: None,
            captured_pointers: CompactU64HashMap::new(),
            active_pointers: CompactU64HashSet::new(),
            last_pointer_positions: CompactU64HashMap::new(),
            pending_events: Vec::new(),
            pending_event_bytes: 0,
            pending_audio: Vec::new(),
            pending_audio_bytes: 0,
            teardown_audio_stops: Vec::new(),
            pending_haptic_order: Vec::new(),
            pending_haptics: CompactU64HashMap::new(),
            stopped_haptic_owners: Vec::new(),
            next_audio_owner_id: 1,
            published_audio: CompactU64HashMap::new(),
            #[cfg(feature = "scripting-luau")]
            audio_installer: None,
            flush_ore_before_draw: false,
        }
    }

    /// Attach a per-player Luau audio processor installer so `<scene3d>` scripts
    /// get the frozen `Audio` global wired to the owning player's audio mixer.
    #[cfg(feature = "scripting-luau")]
    pub fn set_audio_installer(
        &mut self,
        installer: Rc<dyn crate::audio::ExternalAudioProcessorInstaller>,
    ) {
        for (_, script) in self.scripts.iter() {
            if !script.name.is_empty() {
                let raw = Self::decode_script_bytecode_slice(&script.raw_bytecode);
                installer.register_module(&script.name, raw);
            }
        }
        self.audio_installer = Some(installer);
    }

    #[inline]
    fn alloc_audio_owner_id(&mut self) -> u64 {
        let id = self.next_audio_owner_id;
        self.next_audio_owner_id = self.next_audio_owner_id.saturating_add(1);
        id
    }

    /// Cancel unpublished play commands for `owner_id`, move any explicit stops into
    /// `teardown_audio_stops`, and synthesize stop commands for every clip still tracked
    /// as published for `owner_id` without consuming the live `pending_audio` budget.
    fn stop_scene_audio(&mut self, owner_id: u64, node: NodeIdx) {
        let mut kept = Vec::with_capacity(self.pending_audio.len());
        for cmd in std::mem::take(&mut self.pending_audio) {
            if cmd.owner_id != owner_id {
                kept.push(cmd);
            } else if cmd.stop {
                let already_stopping = self
                    .teardown_audio_stops
                    .iter()
                    .any(|c| c.owner_id == owner_id && c.path == cmd.path);
                if !already_stopping {
                    self.teardown_audio_stops.push(cmd);
                }
            }
        }
        self.pending_audio = kept;
        if let Some(published) = self.published_audio.remove(&owner_id) {
            for path in published {
                let already_stopping = self
                    .teardown_audio_stops
                    .iter()
                    .any(|c| c.owner_id == owner_id && c.path == path);
                if !already_stopping {
                    self.teardown_audio_stops.push(Scene3dAudioCommand {
                        node,
                        owner_id,
                        path,
                        stop: true,
                        volume: 0.0,
                        pitch: 1.0,
                        looping: false,
                    });
                }
            }
        }
        self.pending_audio_bytes = self
            .pending_audio
            .iter()
            .fold(0usize, |acc, cmd| acc.saturating_add(audio_cmd_bytes(cmd)));
    }

    /// Assign the engine-local [`crate::haptic::HapticQueue`] owner ID for a `<scene3d>` entry.
    pub fn set_haptic_owner_id(&mut self, id: Scene3dId, owner_id: u64) {
        if let Some(e) = self.entries.get_mut(id.as_usize()).filter(|e| e.alive) {
            e.haptic_owner_id = owner_id;
        }
    }

    fn stop_scene_haptics(&mut self, id: Scene3dId, owner_id: u64) {
        if self.pending_haptics.remove(&id).is_some() {
            self.pending_haptic_order.retain(|&sid| sid != id);
        }
        if let Some(e) = self.entries.get(id.as_usize()) {
            e.world.borrow_mut().pending_haptics.clear();
        }
        if owner_id != 0 {
            self.stopped_haptic_owners.push(owner_id);
        }
    }

    /// Drain haptic owner IDs stopped by `<scene3d>` lifecycle boundaries.
    pub fn take_stopped_haptic_owners(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.stopped_haptic_owners)
    }

    /// Drain pending per-`<scene3d>` haptic request queues in call order.
    pub fn take_pending_haptics(&mut self) -> Vec<(NodeIdx, u64, Vec<ScriptHapticRequest>)> {
        let order = std::mem::take(&mut self.pending_haptic_order);
        let mut map = std::mem::take(&mut self.pending_haptics);
        let mut out = Vec::with_capacity(order.len());
        for sid in order {
            let Some(reqs) = map.remove(&sid) else {
                continue;
            };
            if let Some(e) = self.entries.get(sid.as_usize()).filter(|e| e.alive)
                && !reqs.is_empty()
            {
                out.push((e.node, e.haptic_owner_id, reqs));
            }
        }
        out
    }

    /// Discard unpublished `<scene3d>` haptic requests without dropping lifecycle stops.
    pub fn discard_pending_haptics(&mut self) {
        self.pending_haptic_order.clear();
        self.pending_haptics.clear();
        for e in &self.entries {
            e.world.borrow_mut().pending_haptics.clear();
        }
    }

    /// Iterate `(node, haptic_owner_id)` for every live `<scene3d>` entry with an assigned haptic owner.
    pub fn active_haptic_owners(&self) -> impl Iterator<Item = (NodeIdx, u64)> + '_ {
        self.entries
            .iter()
            .filter(|e| e.alive && e.haptic_owner_id != 0)
            .map(|e| (e.node, e.haptic_owner_id))
    }

    /// Finish disabling a failed `<scene3d>` entry: discard any undrained events/audio/haptics
    /// queued by the failing callback, stop any active/published audio and haptics for this owner,
    /// and release all captured pointers.
    fn finish_entry_failure(&mut self, id: Scene3dId) {
        if let Some(e) = self.entries.get_mut(id.as_usize()) {
            #[cfg(feature = "scripting-luau")]
            if let Some(vm) = e.vm_state.as_mut() {
                vm.dispose_audio();
            }
            let mut w = e.world.borrow_mut();
            w.pending_emits.clear();
            w.pending_emit_bytes = 0;
            w.pending_audio.clear();
            w.pending_audio_bytes = 0;
            w.pending_haptics.clear();
            let owner_id = e.audio_owner_id;
            let haptic_owner_id = e.haptic_owner_id;
            let node = e.node;
            drop(w);
            self.stop_scene_audio(owner_id, node);
            self.stop_scene_haptics(id, haptic_owner_id);
        }
        self.release_entry_captures(id);
    }

    pub fn shared_gpu_assets(&self) -> SharedModel3dAssetCache {
        self.gpu.shared_assets()
    }

    /// Return the current value stored on a live `<scene3d>` `ScriptInput` slot.
    pub fn input_slot_value(&self, slot_id: u32) -> Option<&ScriptInputValue> {
        self.input_slots
            .get(slot_id as usize)
            .filter(|s| s.alive)
            .map(|s| &s.value)
    }

    /// Mark any live `<scene3d>` entry actively rendering `vid` dirty so recycled
    /// hardware video textures invalidate cached offscreen frames immediately on host presentation.
    pub fn mark_video_dirty(&mut self, vid: VideoId) {
        for e in &mut self.entries {
            if !e.alive {
                continue;
            }
            if e.last_video_frames.contains_key(&vid) {
                e.world.borrow_mut().dirty_render = true;
            }
        }
    }

    /// Update the display scale (`pixel_ratio`) for all `<scene3d>` worlds.
    /// Does NOT run Luau callbacks inline (so rendering never mutates event queues
    /// or `owes_time` mid-draw); controllers defining `resize` are marked pending
    /// and run cleanly on the next `advance`/`step`. Returns `true` when changed.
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
        for e in &mut self.entries {
            if !e.alive {
                continue;
            }
            {
                let mut w = e.world.borrow_mut();
                w.pixel_ratio = pr;
                w.dirty_render = true;
            }
            #[cfg(feature = "scripting-luau")]
            if e.initialized
                && !e.init_failed
                && e.vm_state
                    .as_ref()
                    .is_some_and(|vm| vm.has_resize() || vm.has_advance())
            {
                e.pixel_ratio_dirty = true;
            }
        }
        true
    }

    /// Advance the command-batch sequence counter after applying a command buffer
    /// so subsequent trigger writes on still-uninitialized or sleeping scenes are
    /// distinguished from initial mount values.
    #[inline]
    pub fn advance_batch_seq(&mut self) {
        self.batch_seq = self.batch_seq.wrapping_add(1);
    }

    /// Returns whether any initialized, awake `<scene3d>` controller has a pending
    /// pixel-ratio `resize` callback awaiting the next player `step()`.
    pub fn has_pending_pixel_ratio_resize(&self, tree: &TreeTable) -> bool {
        self.entries.iter().any(|e| {
            e.alive
                && e.initialized
                && !e.init_failed
                && e.pixel_ratio_dirty
                && Self::entry_is_awake(e.node, tree)
        })
    }

    fn release_entry_captures(&mut self, id: Scene3dId) {
        self.captured_pointers.retain(|_, (cid, ..)| *cid != id);
        self.last_pointer_positions.retain(|(_, cid), _| cid != id);
    }

    /// Parses a Rive `SignedContent` envelope (`[flags:1][sig:64 if bit7][content]`),
    /// matching `nux_scripting::envelope::SignedContent::parse`.
    fn parse_signed_content_envelope(data: &[u8]) -> Option<&[u8]> {
        let (&flags, rest) = data.split_first()?;
        if flags & 0x80 != 0 {
            if rest.len() < 64 {
                return None;
            }
            Some(&rest[64..])
        } else {
            Some(rest)
        }
    }

    /// Decodes either a `SignedContent`-enveloped script payload (including nonzero
    /// envelope versions and signed envelopes) or raw Luau bytecode into a borrowed
    /// slice of raw Luau bytecode without allocating a throwaway Luau VM.
    pub fn decode_script_bytecode_slice(data: &[u8]) -> &[u8] {
        #[cfg(feature = "scripting-luau")]
        {
            if let Some(inner) = Self::parse_signed_content_envelope(data)
                && luau_bindings::Scene3dVmState::can_load_bytecode(inner)
            {
                return inner;
            }
            if luau_bindings::Scene3dVmState::can_load_bytecode(data) {
                return data;
            }
        }
        if let Some(inner) = Self::parse_signed_content_envelope(data)
            && !inner.is_empty()
            && (data[0] == 0 || (data[0] & 0x80 != 0))
        {
            return inner;
        }
        data
    }

    /// Decodes either a `SignedContent`-enveloped script payload (including nonzero
    /// envelope versions and signed envelopes) or raw Luau bytecode into raw Luau
    /// bytecode for the Scene3D VM.
    pub fn decode_script_bytecode(data: &[u8]) -> Vec<u8> {
        Self::decode_script_bytecode_slice(data).to_vec()
    }

    /// Structurally validates a `SignedContent`-enveloped Luau script payload and
    /// returns its static module summary without allocating a Luau VM.
    pub fn inspect_enveloped_script_bytecode(
        payload: &[u8],
    ) -> Result<Scene3dScriptModuleSummary, String> {
        let Some(inner) = Self::parse_signed_content_envelope(payload) else {
            return Err("invalid SignedContent envelope".to_owned());
        };
        #[cfg(feature = "scripting-luau")]
        {
            let max_bytes = crate::script::hardened_luau_limits().max_bytecode_bytes;
            if inner.is_empty() {
                return Err("empty Luau bytecode payload".to_owned());
            }
            if inner.len() > max_bytes {
                return Err(format!(
                    "bytecode size {} exceeds limit {max_bytes}",
                    inner.len()
                ));
            }
            let summary =
                nux_luau_vm::validate_bytecode_summary(inner).map_err(|e| e.to_string())?;
            Ok(Scene3dScriptModuleSummary {
                main_returns_pure_closure: summary.main_returns_pure_closure,
                references_scene3d_globals: summary.references_scene3d_globals,
                main_requires_scene3d_at_load: summary.main_requires_scene3d_at_load,
                main_may_return_table: summary.main_may_return_table,
                estimated_load_heap_bytes: summary.estimated_load_heap_bytes,
                has_env_dependent_constants: summary.has_env_dependent_constants,
                fits_hardened_vm_zero_boot: luau_bindings::summary_fits_hardened_vm_zero_boot(
                    &summary, 0,
                ),
            })
        }
        #[cfg(not(feature = "scripting-luau"))]
        {
            let _ = inner;
            Err("Luau scripting disabled".to_owned())
        }
    }

    #[cfg(feature = "scripting-luau")]
    pub(crate) fn can_load_raw_bytecode(decoded: &[u8]) -> bool {
        luau_bindings::Scene3dVmState::can_load_bytecode(decoded)
    }

    /// Strictly validates a `SignedContent`-enveloped script payload (as passed to
    /// `EngineScriptHost::register_script` / `nux_file_register_script`) as a
    /// Scene3D controller module.
    pub fn validate_scene3d_enveloped_module(name: &str, payload: &[u8]) -> bool {
        #[cfg(feature = "scripting-luau")]
        {
            let Some(inner) = Self::parse_signed_content_envelope(payload) else {
                return false;
            };
            luau_bindings::Scene3dVmState::validate_module(name, inner)
        }
        #[cfg(not(feature = "scripting-luau"))]
        {
            let _ = (name, payload);
            false
        }
    }

    /// Validates that `bytecode` (either `SignedContent`-enveloped or raw Luau
    /// bytecode) executes cleanly at module scope inside a bounded Scene3D VM
    /// (`Vec3`/`Quat`/`Mat4`/`Color`/`Mesh3D` globals) and returns a Scene3D
    /// factory function or handler table.
    pub fn validate_scene3d_module(name: &str, bytecode: &[u8]) -> bool {
        #[cfg(feature = "scripting-luau")]
        {
            let decoded = Self::decode_script_bytecode_slice(bytecode);
            luau_bindings::Scene3dVmState::validate_module(name, decoded)
        }
        #[cfg(not(feature = "scripting-luau"))]
        {
            let _ = (name, bytecode);
            false
        }
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.node_to_entry.is_empty()
    }

    #[inline]
    pub fn has_script_asset(&self, asset_id: u32) -> bool {
        self.scripts.contains_key(&asset_id)
    }

    #[inline]
    pub fn script_matches(&self, asset_id: u32, name: &str, bytecode: &[u8]) -> bool {
        self.scripts
            .get(&asset_id)
            .is_some_and(|s| s.name == name && s.raw_bytecode == bytecode)
    }

    pub fn set_step_budget(&mut self, max_steps: u64) {
        self.step_budget.set(max_steps.max(1));
    }

    pub fn set_reduced_motion(&mut self, reduced: bool) {
        if self.reduced_motion == reduced {
            return;
        }
        self.reduced_motion = reduced;
        for entry in &mut self.entries {
            if entry.alive {
                entry.world.borrow_mut().reduced_motion = reduced;
                entry.world.borrow_mut().dirty_render = true;
                if entry.initialized
                    && !entry.init_failed
                    && entry.reduce_motion_policy == Scene3dReduceMotionPolicy::Notify
                {
                    entry.inputs_dirty = true;
                    #[cfg(feature = "scripting-luau")]
                    if entry
                        .vm_state
                        .as_ref()
                        .is_some_and(luau_bindings::Scene3dVmState::has_advance)
                    {
                        entry.advance_wants_time = true;
                        entry.needs_settle_advance = true;
                    }
                }
            }
        }
    }

    /// Configures a deterministic seed for `math.random` / VM string hashing (used in `primer test`).
    pub fn set_deterministic_seed(&mut self, seed: Option<u64>) {
        self.deterministic_seed = seed;
    }

    /// Registers or replaces Scene3D script bytecode. Defers controller
    /// instantiation to [`Self::instantiate_pending`] so sibling shaders and
    /// models synchronized in the same batch are available during `init(self)`.
    /// Returns `true` if any live Scene3D entry was affected/invalidated.
    pub fn register_script_bytecode(
        &mut self,
        asset_id: u32,
        name: impl Into<String>,
        bytecode: Vec<u8>,
    ) -> bool {
        let name = name.into();
        let unchanged_name_and_bytes = self
            .scripts
            .get(&asset_id)
            .is_some_and(|prev| prev.name == name && prev.raw_bytecode == bytecode);
        if unchanged_name_and_bytes {
            if !name.is_empty() && !self.script_names.contains_key(&name) {
                self.script_names.insert(name.clone(), asset_id);
            }
        } else {
            // Evict any stale aliases owned by `asset_id` before recording the current name,
            // consistent with `EngineAssetStore::register_script`, `sync_model_asset`, and `sync_shader_asset`.
            self.script_names.retain(|_, id| *id != asset_id);
            if !name.is_empty() {
                self.script_names.insert(name.clone(), asset_id);
            }
        }
        // Skip decoding and probe VM creation when the raw payload is unchanged, while
        // still allowing entries bound to a renamed asset to resolve and initialize.
        let bytecode_unchanged = if let Some(prev) = self.scripts.get_mut(&asset_id)
            && prev.raw_bytecode == bytecode
        {
            if prev.name != name {
                prev.name = name.clone();
            }
            true
        } else {
            self.scripts.insert(
                asset_id,
                Scene3dScriptAsset {
                    name: name.clone(),
                    raw_bytecode: bytecode,
                    decoded_bytecode: None,
                },
            );
            false
        };
        #[cfg(feature = "scripting-luau")]
        if let Some(installer) = self.audio_installer.as_ref()
            && !name.is_empty()
            && let Some(asset) = self.scripts.get(&asset_id)
        {
            let raw = Self::decode_script_bytecode_slice(&asset.raw_bytecode);
            installer.register_module(&name, raw);
        }
        let mut invalidated_any = false;
        {
            let mut to_reset = Vec::new();
            for (i, e) in self.entries.iter_mut().enumerate() {
                if !e.alive {
                    continue;
                }
                let next_script_id = if let Some(bound_name) = e.script_asset_name.as_deref() {
                    let resolved_id = self.script_names.get(bound_name).unwrap_or(u32::MAX);
                    let matched_by_name = !name.is_empty() && bound_name == name.as_str();
                    let alias_lost = !matched_by_name && e.script_asset_id == asset_id;
                    if alias_lost {
                        // A name-bound controller's previous script ID was renamed away:
                        // detach/rebind to whatever `bound_name` currently resolves to.
                        Some(resolved_id)
                    } else if matched_by_name {
                        let should_reset = if unchanged_name_and_bytes {
                            // Unchanged replay of an existing script must never steal an entry
                            // already bound to a different colliding ID; only bind unresolved entries.
                            e.script_asset_id == u32::MAX
                        } else if bytecode_unchanged {
                            e.script_asset_id != asset_id
                        } else {
                            true
                        };
                        should_reset.then_some(asset_id)
                    } else {
                        None
                    }
                } else {
                    // Explicit numeric ID binding: preserve across name-only updates,
                    // reload when bytecode actually changes.
                    (e.script_asset_id == asset_id && !bytecode_unchanged).then_some(asset_id)
                };
                if let Some(new_script_id) = next_script_id {
                    let replacing_controller = e.initialized || e.init_failed;
                    e.script_asset_id = new_script_id;
                    e.initialized = false;
                    e.init_failed = false;
                    e.waiting_models.clear();
                    e.waiting_materials.clear();
                    e.advance_wants_time = false;
                    e.needs_settle_advance = false;
                    e.pixel_ratio_dirty = false;
                    if replacing_controller {
                        e.pending_triggers.clear();
                    }
                    e.last_error = None;
                    e.release_surface_targets();
                    e.last_video_frames.clear();
                    #[cfg(feature = "scripting-luau")]
                    {
                        e.vm_state = None;
                    }
                    let old_audio_owner = e.audio_owner_id;
                    let old_haptic_owner = e.haptic_owner_id;
                    to_reset.push((
                        Scene3dId(i as u32),
                        e.node,
                        old_audio_owner,
                        old_haptic_owner,
                        Rc::clone(&e.world),
                    ));
                    invalidated_any = true;
                }
            }
            for (sid, owner_node, old_audio_owner, old_haptic_owner, world_rc) in to_reset {
                self.captured_pointers.retain(|_, (cid, ..)| *cid != sid);
                self.last_pointer_positions
                    .retain(|(_, cid), _| cid != sid);
                self.stop_scene_audio(old_audio_owner, owner_node);
                self.stop_scene_haptics(sid, old_haptic_owner);
                let new_audio_owner = self.alloc_audio_owner_id();
                if let Some(e) = self.entries.get_mut(sid.as_usize()) {
                    e.audio_owner_id = new_audio_owner;
                }
                let mut w = world_rc.borrow_mut();
                let (env, exp, tm, sm, width, height, pr, rm) = (
                    w.environment,
                    w.exposure,
                    w.tone_mapping,
                    w.shadow_mode,
                    w.width,
                    w.height,
                    w.pixel_ratio,
                    w.reduced_motion,
                );
                *w = Scene3dWorld::new(
                    owner_node,
                    Rc::clone(&self.registry),
                    Rc::clone(&self.next_gpu_mesh_id),
                );
                w.audio_owner_id = new_audio_owner;
                w.environment = env;
                w.exposure = exp;
                w.tone_mapping = tm;
                w.shadow_mode = sm;
                w.width = width;
                w.height = height;
                w.pixel_ratio = pr;
                w.reduced_motion = rm;
            }
        }
        invalidated_any
    }

    #[inline]
    pub fn has_cached_model_assets(&self) -> bool {
        !self.registry.borrow().models_by_id.is_empty()
    }

    /// Returns `true` iff any live `<scene3d>` entry has already initialized,
    /// failed initialization, queued waiting model specs, or spawned entities
    /// (meaning model asset updates must notify live worlds/controllers rather
    /// than only populating the registry).
    pub fn has_active_worlds(&self) -> bool {
        self.entries.iter().any(|e| {
            e.alive
                && (e.initialized
                    || e.init_failed
                    || !e.waiting_models.is_empty()
                    || !e.world.borrow().alive.is_empty())
        })
    }

    /// Evict cached CPU and GPU state for `asset_id` when its stored revision is
    /// superseded by `current_revision` (used when a retired 3D scene skips
    /// eager re-baking of replacement `.glb` assets).
    pub fn evict_superseded_model_asset(&mut self, asset_id: u32, current_revision: u64) -> bool {
        let mut reg = self.registry.borrow_mut();
        let superseded = reg
            .models_by_id
            .get(&asset_id)
            .is_some_and(|existing| existing.revision != current_revision);
        if !superseded {
            return false;
        }
        let mut removed_name: Option<String> = None;
        if let Some(removed) = reg.models_by_id.remove(&asset_id)
            && !removed.name.is_empty()
            && reg.model_names.get(&removed.name) == Some(&asset_id)
        {
            reg.model_names.remove(&removed.name);
            removed_name = Some(removed.name);
        }
        reg.model_prim_bounds.remove(&asset_id);
        reg.model_prim_morph_bounds.remove(&asset_id);
        drop(reg);
        self.gpu.invalidate_model_asset(asset_id);
        let mut failed_ids: Vec<Scene3dId> = Vec::new();
        for (entry_idx, e) in self.entries.iter_mut().enumerate() {
            if !e.alive {
                continue;
            }
            {
                let mut w = e.world.borrow_mut();
                for idx in 0..w.alive.len() {
                    if !w.alive[idx] {
                        continue;
                    }
                    let matches_model = matches!(
                        w.source[idx],
                        EntityGeometrySource::Model { asset_id: aid, .. } if aid == asset_id
                    );
                    if !matches_model {
                        continue;
                    }
                    w.dirty_world[idx] = true;
                    w.anim_bounds_dirty[idx] = true;
                    w.deform_fallback_draws[idx].clear();
                    w.clear_entity_crossfade(idx);
                    if let Some(anim) = w.anim_state[idx].as_mut() {
                        anim.clip_index = None;
                        anim.playing = false;
                        anim.time = 0.0;
                        anim.bone_overrides.clear();
                        for entry in &mut anim.saved_bone_overrides {
                            entry.resolved_node = None;
                        }
                    }
                }
                w.dirty_transforms = true;
                w.dirty_render = true;
            }
            if e.initialized && !e.init_failed {
                let matching: Vec<(String, ScriptInputValue)> = e
                    .inputs
                    .iter()
                    .filter(|(_, v)| match v {
                        ScriptInputValue::Model3d(Some(spec)) => {
                            spec.matches_asset(asset_id, removed_name.as_deref().unwrap_or(""))
                        }
                        _ => false,
                    })
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                if !matching.is_empty() {
                    #[cfg(feature = "scripting-luau")]
                    let mut write_err: Option<ScriptError> = None;
                    #[cfg(feature = "scripting-luau")]
                    if let Some(vm) = e.vm_state.as_mut() {
                        for (k, v) in &matching {
                            if let Err(err) = vm.write_input(k, v, &e.slot_videos, &e.world) {
                                write_err = Some(err);
                                break;
                            }
                        }
                        if write_err.is_none() && vm.has_advance() {
                            e.advance_wants_time = true;
                            e.needs_settle_advance = true;
                        }
                    }
                    #[cfg(feature = "scripting-luau")]
                    if let Some(err) = write_err {
                        e.fail_runtime(err);
                        failed_ids.push(Scene3dId(entry_idx as u32));
                    } else {
                        e.inputs_dirty = true;
                    }
                    #[cfg(not(feature = "scripting-luau"))]
                    {
                        e.inputs_dirty = true;
                    }
                }
            }
        }
        for fid in failed_ids {
            self.finish_entry_failure(fid);
        }
        true
    }

    pub fn sync_model_asset(&mut self, asset: RegisteredModel3dAsset) -> bool {
        self.sync_model_asset_inner(asset, true)
    }

    /// Populate the Scene3D asset registry and invalidate GPU cache for `asset`
    /// without scanning `self.entries` (used during initial bulk mount when no
    /// `<scene3d>` controller has initialized yet, keeping initial mount O(M+N)).
    pub(crate) fn sync_model_asset_registry_only(&mut self, asset: RegisteredModel3dAsset) {
        let _ = self.sync_model_asset_inner(asset, false);
    }

    fn sync_model_asset_inner(
        &mut self,
        asset: RegisteredModel3dAsset,
        update_entries: bool,
    ) -> bool {
        let aid = asset.asset_id;
        let name = asset.name.clone();
        // Precompute local-space rest AABB per baked primitive once on registration
        // so `draw_scene3d` shadow-bounds calculations never re-scan mesh vertices.
        let prim_bounds: Vec<([f32; 3], [f32; 3])> = asset
            .baked
            .meshes
            .iter()
            .map(|bm| {
                let mut bmin = [f32::INFINITY; 3];
                let mut bmax = [f32::NEG_INFINITY; 3];
                let mut any = false;
                for v in &bm.vertices {
                    if v.position.iter().all(|c| c.is_finite()) {
                        for c in 0..3 {
                            bmin[c] = bmin[c].min(v.position[c]);
                            bmax[c] = bmax[c].max(v.position[c]);
                        }
                        any = true;
                    }
                }
                if any {
                    (bmin, bmax)
                } else {
                    ([-0.5; 3], [0.5; 3])
                }
            })
            .collect();
        let prim_morph_bounds: Vec<Option<PrimMorphBounds>> = asset
            .baked
            .meshes
            .iter()
            .map(|bm| {
                let prim = asset
                    .model
                    .meshes
                    .get(bm.mesh)
                    .and_then(|m| m.primitives.get(bm.primitive))?;
                let is_skinned = bm.skin.is_some();
                if prim.morph_targets.is_empty() && !is_skinned {
                    return None;
                }
                let mut base_min = [f32::INFINITY; 3];
                let mut base_max = [f32::NEG_INFINITY; 3];
                let mut any_base = false;
                for &p in prim.positions.iter() {
                    if p.iter().all(|c| c.is_finite()) {
                        for c in 0..3 {
                            base_min[c] = base_min[c].min(p[c]);
                            base_max[c] = base_max[c].max(p[c]);
                        }
                        any_base = true;
                    }
                }
                if !any_base {
                    return None;
                }
                let deltas = prim
                    .morph_targets
                    .iter()
                    .map(|mt| {
                        let Some(pos) = mt.positions.as_deref() else {
                            return ([0.0; 3], [0.0; 3]);
                        };
                        let mut dmin = [f32::INFINITY; 3];
                        let mut dmax = [f32::NEG_INFINITY; 3];
                        let mut any_d = false;
                        for &d in pos.iter() {
                            if d.iter().all(|c| c.is_finite()) {
                                for c in 0..3 {
                                    dmin[c] = dmin[c].min(d[c]);
                                    dmax[c] = dmax[c].max(d[c]);
                                }
                                any_d = true;
                            }
                        }
                        if any_d {
                            (dmin, dmax)
                        } else {
                            ([0.0; 3], [0.0; 3])
                        }
                    })
                    .collect();
                Some((base_min, base_max, deltas))
            })
            .collect();
        if !update_entries {
            self.gpu.invalidate_model_asset(aid);
            let mut reg_guard = self.registry.borrow_mut();
            let reg = &mut *reg_guard;
            if let Some(prev) = reg.models_by_id.get(&aid)
                && !prev.name.is_empty()
                && prev.name != name
                && reg.model_names.get(&prev.name) == Some(&aid)
            {
                reg.model_names.remove(&prev.name);
            }
            if !name.is_empty() {
                reg.model_names.insert(name, aid);
            }
            reg.model_prim_bounds.insert(aid, prim_bounds);
            reg.model_prim_morph_bounds.insert(aid, prim_morph_bounds);
            reg.models_by_id.insert(aid, asset);
            return false;
        }
        let new_anims: Vec<(Option<String>, f32)> = asset
            .model
            .animations
            .iter()
            .map(|c| (c.name.clone(), c.duration))
            .collect();
        let new_joint_nodes = asset.model.unique_joint_nodes();
        let mut new_node_indices: CompactStringHashMap<usize> = CompactStringHashMap::new();
        // Match `Model::find_bone_node_by_name`: prefer skin joint nodes first,
        // then fall back to remaining named nodes in encounter order.
        for skin in &asset.model.skins {
            for &joint_idx in &skin.joints {
                if let Some(bname) = asset
                    .model
                    .nodes
                    .get(joint_idx)
                    .and_then(|n| n.name.as_ref())
                {
                    let _ = new_node_indices.get_or_insert_with(bname.clone(), || joint_idx);
                }
            }
        }
        for (ni, n) in asset.model.nodes.iter().enumerate() {
            if let Some(ref bname) = n.name {
                let _ = new_node_indices.get_or_insert_with(bname.clone(), || ni);
            }
        }
        let mut new_mat_indices: CompactStringHashMap<usize> = CompactStringHashMap::new();
        for (mi, m) in asset.model.materials.iter().enumerate() {
            if let Some(ref mname) = m.name {
                let _ = new_mat_indices.get_or_insert_with(mname.clone(), || mi);
            }
        }
        let new_model = std::sync::Arc::clone(&asset.model);
        self.gpu.invalidate_model_asset(aid);
        let mut reg = self.registry.borrow_mut();
        // Record aliases previously owned by this ID that are being removed/renamed.
        let removed_names: Vec<String> = reg
            .model_names
            .iter()
            .filter_map(|(k, &id)| (id == aid && k != &name).then(|| k.clone()))
            .collect();
        // Remove stale name mappings owned by this ID before inserting the current name.
        reg.model_names.retain(|_, &mut id| id != aid);
        if !name.is_empty() {
            reg.model_names.insert(name.clone(), aid);
        }
        reg.model_prim_bounds.insert(aid, prim_bounds);
        reg.model_prim_morph_bounds.insert(aid, prim_morph_bounds);
        reg.models_by_id.insert(aid, asset);
        drop(reg);
        let mut affected = false;
        let mut failed_ids: Vec<Scene3dId> = Vec::new();
        for (entry_idx, e) in self.entries.iter_mut().enumerate() {
            if !e.alive {
                continue;
            }
            e.cached_prewarm_masks.valid = false;
            affected = true;
            {
                let mut w = e.world.borrow_mut();
                // Invalidate cached bounds for every entity referencing this model
                // (including static ones) and re-resolve named clips/bones on animated ones.
                for idx in 0..w.alive.len() {
                    if !w.alive[idx] {
                        continue;
                    }
                    let matches_model = matches!(
                        w.source[idx],
                        EntityGeometrySource::Model { asset_id, .. } if asset_id == aid
                    );
                    if !matches_model {
                        continue;
                    }
                    w.dirty_world[idx] = true;
                    w.anim_bounds_dirty[idx] = true;
                    w.deform_fallback_draws[idx].clear();
                    if !w.named_slot_materials[idx].is_empty() {
                        let mut named_entries = std::mem::take(&mut w.named_slot_materials[idx]);
                        // First remove old indices owned by named overrides so swapped slot
                        // names do not erase each other during rebinding.
                        for (_, &(prev_idx, handle)) in &named_entries {
                            if let Some(pi) = prev_idx
                                && w.slot_materials[idx].get(&pi) == Some(&handle)
                            {
                                w.slot_materials[idx].remove(&pi);
                            }
                        }
                        let mut rebound = SharedStringMap::with_capacity(named_entries.len());
                        for (mname, (_, handle)) in named_entries.drain_pairs() {
                            let next_idx = new_mat_indices.get(&mname).copied();
                            if let Some(ni) = next_idx {
                                w.slot_materials[idx].insert(ni, handle);
                            }
                            rebound.insert(mname, (next_idx, handle));
                        }
                        w.named_slot_materials[idx] = rebound;
                        w.material_binding_revision =
                            w.material_binding_revision.wrapping_add(1);
                    }
                    let mut drop_crossfade = false;
                    if let Some(anim) = w.anim_state[idx].as_mut() {
                        let resolved = anim
                            .clip_selector
                            .as_ref()
                            .and_then(|sel| sel.resolve(&new_model));
                        anim.clip_index = resolved;
                        if let Some(ci) = resolved {
                            let dur = new_anims[ci].1;
                            if dur > 1e-6 {
                                anim.time = anim.time.clamp(0.0, dur);
                            } else {
                                anim.time = 0.0;
                            }
                        } else {
                            anim.playing = false;
                            anim.time = 0.0;
                        }
                        if let Some(cf) = anim.crossfade.as_mut() {
                            if resolved.is_none() {
                                drop_crossfade = true;
                            } else {
                                match &mut cf.from {
                                    CrossfadeFrom::Rest => {}
                                    CrossfadeFrom::Snapshot { .. } => {
                                        drop_crossfade = true;
                                    }
                                    CrossfadeFrom::Clip {
                                        clip_selector,
                                        clip_index,
                                        time,
                                        ..
                                    } => {
                                        let from_res = clip_selector
                                            .as_ref()
                                            .and_then(|sel| sel.resolve(&new_model));
                                        if let Some(fci) = from_res {
                                            *clip_index = Some(fci);
                                            let fdur = new_anims[fci].1;
                                            *time = if fdur > 1e-6 {
                                                time.clamp(0.0, fdur)
                                            } else {
                                                0.0
                                            };
                                        } else {
                                            drop_crossfade = true;
                                        }
                                    }
                                }
                            }
                        }
                        anim.bone_overrides.clear();
                        let saved_prev = std::mem::take(&mut anim.saved_bone_overrides);
                        let mut kept_saved: Vec<SavedBoneOverride> =
                            Vec::with_capacity(saved_prev.len());
                        let mut node_to_slot: CompactU64HashMap<usize, usize> =
                            CompactU64HashMap::new();
                        for mut entry in saved_prev {
                            let resolved_idx = match &entry.selector {
                                OwnedBoneSelector::Name(name) => {
                                    new_node_indices.get(name).copied()
                                }
                                OwnedBoneSelector::Index(jidx) => {
                                    new_joint_nodes.get(*jidx).copied()
                                }
                            };
                            if let Some(new_idx) = resolved_idx {
                                let ov = nux_model3d::BoneRotationOverride {
                                    node: new_idx,
                                    rotation: entry.rotation,
                                    mode: entry.mode,
                                    weight: entry.weight,
                                };
                                entry.resolved_node = Some(new_idx);
                                if let Some(&slot) = node_to_slot.get(&new_idx) {
                                    if let Some(dst_ov) = anim.bone_overrides.get_mut(slot) {
                                        *dst_ov = ov;
                                    }
                                    if let Some(dst_saved) = kept_saved.get_mut(slot) {
                                        *dst_saved = entry;
                                    }
                                } else {
                                    let slot = anim.bone_overrides.len();
                                    node_to_slot.insert(new_idx, slot);
                                    anim.bone_overrides.push(ov);
                                    kept_saved.push(entry);
                                }
                            }
                        }
                        anim.saved_bone_overrides = kept_saved;
                        w.dirty_world[idx] = true;
                    }
                    if drop_crossfade {
                        w.clear_entity_crossfade(idx);
                    }
                }
                w.dirty_transforms = true;
                w.dirty_render = true;
            }
            // Recover controllers deferred or failed waiting for this model.
            if !e.initialized {
                let waited = e
                    .waiting_models
                    .iter()
                    .any(|spec| spec.matches_asset(aid, &name));
                if waited {
                    e.waiting_models
                        .retain(|spec| !spec.matches_asset(aid, &name));
                    if e.init_failed {
                        e.init_failed = false;
                        e.waiting_models.clear();
                        e.waiting_materials.clear();
                        e.last_error = None;
                    }
                }
            }
            if e.initialized && !e.init_failed {
                let matching: Vec<(String, ScriptInputValue)> = e
                    .inputs
                    .iter()
                    .filter(|(_, v)| match v {
                        ScriptInputValue::Model3d(Some(spec)) => {
                            spec.matches_asset(aid, &name)
                                || matches!(
                                    spec,
                                    ScriptAssetRef::Name(n)
                                        if removed_names.iter().any(|r| r == n)
                                )
                        }
                        _ => false,
                    })
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                if !matching.is_empty() {
                    #[cfg(feature = "scripting-luau")]
                    let mut write_err: Option<ScriptError> = None;
                    #[cfg(feature = "scripting-luau")]
                    if let Some(vm) = e.vm_state.as_mut() {
                        for (k, v) in &matching {
                            if let Err(err) = vm.write_input(k, v, &e.slot_videos, &e.world) {
                                write_err = Some(err);
                                break;
                            }
                        }
                        if write_err.is_none() && vm.has_advance() {
                            e.advance_wants_time = true;
                            e.needs_settle_advance = true;
                        }
                    }
                    #[cfg(feature = "scripting-luau")]
                    if let Some(err) = write_err {
                        e.fail_runtime(err);
                        failed_ids.push(Scene3dId(entry_idx as u32));
                    } else {
                        e.inputs_dirty = true;
                    }
                    #[cfg(not(feature = "scripting-luau"))]
                    {
                        e.inputs_dirty = true;
                    }
                }
            }
        }
        for fid in failed_ids {
            self.finish_entry_failure(fid);
        }
        affected
    }

    #[inline]
    fn pack_prewarm_key(aid: u32, bm: Scene3dBlendMode, instanced: bool, samples: u32) -> u64 {
        (u64::from(aid) << 12)
            | (u64::from(instanced) << 8)
            | (u64::from(bm as u8) << 4)
            | u64::from(samples.min(15))
    }

    /// Enqueues asynchronous background compilation for registered `Material3d`
    /// shader assets not yet prewarmed on the active GPU context, ordered by:
    /// 1. Active `(blend_mode, instanced)` variants for live mounted `<scene3d>`
    ///    materials so Frame-0 draws compile first across background workers.
    /// 2. Dynamic `AlphaBlend` and instanced (`vs_main_instanced`) readiness
    ///    variants for live mounted materials so mid-animation
    ///    `setAlphaMode("blend")` switches and deferred `InstanceBatch3D` draws
    ///    hit the warm PSO cache with zero synchronous compiles.
    /// 3. Canonical `(default_blend_mode, instanced=false, device_msaa)`
    ///    variants for deferred route shaders.
    ///
    /// No-op on backends without background shader prewarm.
    pub fn prewarm_registered_materials(&mut self, factory: &mut dyn Factory) {
        let reg = self.registry.borrow();
        if reg.shaders_by_id.is_empty() {
            return;
        }
        let Some(target_ore) = resolve_prewarm_ore(factory) else {
            return;
        };
        if !target_ore.borrow().supportsShaderPrewarm() {
            return;
        }
        let identity_ore: WeakOreContextHandle = target_ore
            .borrow()
            .inlineReplayContext()
            .unwrap_or_else(|| Rc::downgrade(&target_ore));
        let same_ore = self
            .last_prewarm_ore
            .as_ref()
            .is_some_and(|w| w.upgrade().is_some() && std::rc::Weak::ptr_eq(w, &identity_ore));
        if !same_ore {
            self.prewarmed_materials.clear();
            self.prewarmed_active_materials.clear();
            self.deferred_prewarm_done = false;
            self.last_prewarm_ore = Some(identity_ore);
        }
        let (has_active_capacity, allow_speculative, device_msaa) = {
            let ctx = target_ore.borrow();
            let msaa = if ctx.features().maxSamples >= 4 {
                4u32
            } else {
                1u32
            };
            (
                ctx.hasShaderPrewarmCapacity(),
                ctx.hasSpeculativeShaderPrewarmCapacity(),
                msaa,
            )
        };
        if !has_active_capacity {
            return;
        }

        /// `(asset_id, blend_mode, double_sided, instanced, speculative, sample_count)`
        type PrewarmCandidate = (u32, Scene3dBlendMode, bool, bool, bool, u32);
        let mut ordered_specs: Vec<PrewarmCandidate> = Vec::new();
        let mut secondary_alpha_specs: Vec<PrewarmCandidate> = Vec::new();
        let mut secondary_inst_specs: Vec<PrewarmCandidate> = Vec::new();
        let mut seen_keys: CompactFastU64HashSet<u64> = CompactFastU64HashSet::new();

        // 1. Prioritize exact active `(blend_mode, instanced)` variants for live
        //    mounted `<scene3d>` materials, while queuing dynamic `AlphaBlend`
        //    and speculative `vs_main_instanced` variants in strictly lower
        //    priority tiers so Frame-0 active draws compile first.
        for entry in &mut self.entries {
            if !entry.alive {
                continue;
            }
            let Ok(w) = entry.world.try_borrow() else {
                continue;
            };
            if w.materials.is_empty() {
                continue;
            }
            let target_samples = entry
                .surface
                .last_sample_count()
                .unwrap_or(device_msaa)
                .min(device_msaa)
                .max(1);

            entry.cached_prewarm_masks.refresh_if_needed(&w);

            for (slot, m) in w.materials.iter().enumerate() {
                if !m.alive || m.shader_asset_id == u32::MAX {
                    continue;
                }
                let aid = m.shader_asset_id;
                if !reg.shaders_by_id.contains_key(&aid) {
                    continue;
                }
                let blend_mode = Scene3dBlendMode::from_alpha_mode(
                    m.alpha_mode_override.unwrap_or(m.shader_flags.alpha_mode),
                );
                let double_sided = m
                    .double_sided_override
                    .unwrap_or(m.shader_flags.double_sided);
                let in_batch = entry.cached_prewarm_masks.contains_batch(slot);
                let in_entity = entry.cached_prewarm_masks.contains_entity(slot);
                let want_instanced_active = in_batch && m.supports_instancing;
                let want_non_instanced_active = in_entity || !want_instanced_active;

                if want_non_instanced_active {
                    let key = Self::pack_prewarm_key(aid, blend_mode, false, target_samples);
                    if !self.prewarmed_active_materials.contains(&key) && seen_keys.insert(key) {
                        ordered_specs.push((
                            aid,
                            blend_mode,
                            double_sided,
                            false,
                            false,
                            target_samples,
                        ));
                    }
                }
                if want_instanced_active {
                    let key = Self::pack_prewarm_key(aid, blend_mode, true, target_samples);
                    if !self.prewarmed_active_materials.contains(&key) && seen_keys.insert(key) {
                        ordered_specs.push((
                            aid,
                            blend_mode,
                            double_sided,
                            true,
                            false,
                            target_samples,
                        ));
                    }
                }

                if !allow_speculative {
                    continue;
                }

                // Tier 2a: Prewarm `AlphaBlend` for active mounted materials so
                // dynamic `setAlphaMode("blend")` switches hit the warm cache.
                if blend_mode != Scene3dBlendMode::AlphaBlend {
                    if want_non_instanced_active {
                        let key = Self::pack_prewarm_key(
                            aid,
                            Scene3dBlendMode::AlphaBlend,
                            false,
                            target_samples,
                        );
                        if !self.prewarmed_materials.contains(&key) {
                            secondary_alpha_specs.push((
                                aid,
                                Scene3dBlendMode::AlphaBlend,
                                double_sided,
                                false,
                                true,
                                target_samples,
                            ));
                        }
                    }
                    if want_instanced_active {
                        let key = Self::pack_prewarm_key(
                            aid,
                            Scene3dBlendMode::AlphaBlend,
                            true,
                            target_samples,
                        );
                        if !self.prewarmed_materials.contains(&key) {
                            secondary_alpha_specs.push((
                                aid,
                                Scene3dBlendMode::AlphaBlend,
                                double_sided,
                                true,
                                true,
                                target_samples,
                            ));
                        }
                    }
                }

                // Tier 2b: Prewarm `vs_main_instanced` for mounted materials
                // whose shader supports instancing even if not yet bound to an
                // `InstanceBatch3D` on Frame 0.
                if m.supports_instancing && !want_instanced_active {
                    let key = Self::pack_prewarm_key(aid, blend_mode, true, target_samples);
                    if !self.prewarmed_materials.contains(&key) {
                        secondary_inst_specs.push((
                            aid,
                            blend_mode,
                            double_sided,
                            true,
                            true,
                            target_samples,
                        ));
                    }
                }
            }
        }

        // Append Tier 2a (dynamic AlphaBlend) then Tier 2b (secondary instanced),
        // deduplicating against Tier 1 `seen_keys` so active variants stay first.
        for candidate in secondary_alpha_specs
            .into_iter()
            .chain(secondary_inst_specs)
        {
            let (aid, blend_mode, _, instanced, _, target_samples) = candidate;
            let key = Self::pack_prewarm_key(aid, blend_mode, instanced, target_samples);
            if !self.prewarmed_materials.contains(&key) && seen_keys.insert(key) {
                ordered_specs.push(candidate);
            }
        }

        // 3. Append canonical `(default_blend_mode, instanced=false, device_msaa)`
        //    variants for all registered `Material3d` shaders (deduplicated
        //    strictly by packed variant key, so mounted overrides never hide
        //    canonical defaults for other routes). Skipped in O(1) once all
        //    canonical variants have been admitted or while speculative capacity
        //    is blocked by higher-priority active entries.
        let check_deferred = allow_speculative && !self.deferred_prewarm_done;
        if check_deferred {
            let mut deferred_ids: Vec<u32> = reg.shaders_by_id.keys().collect();
            deferred_ids.sort_unstable();
            for aid in deferred_ids {
                if let Some(sh) = reg.shaders_by_id.get(&aid) {
                    let flags = sh.interface.material_flags;
                    let blend_mode = Scene3dBlendMode::from_alpha_mode(flags.alpha_mode);
                    let key = Self::pack_prewarm_key(aid, blend_mode, false, device_msaa);
                    if !self.prewarmed_materials.contains(&key) && seen_keys.insert(key) {
                        ordered_specs.push((
                            aid,
                            blend_mode,
                            flags.double_sided,
                            false,
                            true,
                            device_msaa,
                        ));
                    }
                }
            }
        }

        if !ordered_specs.is_empty() {
            let specs: Vec<Material3dPrewarmSpec<'_>> = ordered_specs
                .iter()
                .filter_map(
                    |&(aid, blend_mode, double_sided, instanced, speculative, sample_count)| {
                        let sh = reg.shaders_by_id.get(&aid)?;
                        Some(Material3dPrewarmSpec {
                            asset_id: aid,
                            artifact_bytes: &sh.artifact_bytes,
                            provenance: sh.provenance.as_ref(),
                            blend_mode,
                            double_sided,
                            instanced,
                            speculative,
                            sample_count,
                        })
                    },
                )
                .collect();
            let admitted = self.gpu.prewarm_custom_materials(&target_ore, &specs);
            for (spec, was_admitted) in specs.iter().zip(admitted) {
                if was_admitted {
                    let key = Self::pack_prewarm_key(
                        spec.asset_id,
                        spec.blend_mode,
                        spec.instanced,
                        spec.sample_count,
                    );
                    self.prewarmed_materials.insert(key);
                    if !spec.speculative {
                        self.prewarmed_active_materials.insert(key);
                    }
                }
            }
        }

        if check_deferred {
            self.deferred_prewarm_done = reg.shaders_by_id.iter().all(|(aid, sh)| {
                let default_bm =
                    Scene3dBlendMode::from_alpha_mode(sh.interface.material_flags.alpha_mode);
                self.prewarmed_materials
                    .contains(&Self::pack_prewarm_key(aid, default_bm, false, device_msaa))
            });
        }
    }

    pub fn sync_shader_asset(&mut self, asset: RegisteredShaderAsset) -> bool {
        let aid = asset.asset_id;
        let name = asset.name.clone();
        let is_material3d = asset.interface.hook_kind == ShaderHookKind::Material3d;
        let supports_instancing = is_material3d
            && material3d_artifact_supports_instancing(
                &asset.artifact_bytes,
                asset.provenance.as_ref(),
            );
        let new_iface = asset.interface.clone();
        let mut reg = self.registry.borrow_mut();
        let was_material3d_before = reg.shaders_by_id.contains_key(&aid);
        let owned_name_before =
            !name.is_empty() && reg.shader_names.get(&name).copied() == Some(aid);
        // Record aliases previously owned by this ID that are being removed/renamed.
        let removed_names: Vec<String> = reg
            .shader_names
            .iter()
            .filter_map(|(k, &id)| (id == aid && k != &name).then(|| k.clone()))
            .collect();
        if !is_material3d
            && !was_material3d_before
            && !owned_name_before
            && removed_names.is_empty()
        {
            // An unrelated non-Material3D shader (e.g. surface/paint/effect) that was
            // never registered as a Material3D asset must never disturb existing Material3D
            // bindings even when it happens to share the same display name.
            return false;
        }
        // Remove stale name mappings owned by this ID so renames don't leave ghost aliases.
        // Only retain `Material3d` shaders in `Scene3dAssetRegistry` (surface/paint/effect
        // shaders share no Scene3D storage and are removed if an ID changes away from Material3d).
        reg.shader_names.retain(|_, &mut id| id != aid);
        if is_material3d {
            if !name.is_empty() {
                reg.shader_names.insert(name.clone(), aid);
            }
            reg.shaders_by_id.insert(aid, asset);
        } else {
            reg.shaders_by_id.remove(&aid);
        }
        drop(reg);
        self.gpu.invalidate_shader_asset(aid);
        self.deferred_prewarm_done = false;
        for bm in [
            Scene3dBlendMode::Opaque,
            Scene3dBlendMode::AlphaBlend,
            Scene3dBlendMode::Additive,
        ] {
            for instanced in [false, true] {
                for samples in [1u32, 2u32, 4u32] {
                    let key = Self::pack_prewarm_key(aid, bm, instanced, samples);
                    self.prewarmed_materials.remove(&key);
                    self.prewarmed_active_materials.remove(&key);
                }
            }
        }
        let mut affected = false;
        let mut failed_ids: Vec<Scene3dId> = Vec::new();
        for (entry_idx, e) in self.entries.iter_mut().enumerate() {
            if !e.alive {
                continue;
            }
            e.cached_prewarm_masks.valid = false;
            affected = true;
            {
                let mut w = e.world.borrow_mut();
                for m in &mut w.materials {
                    if !m.alive {
                        continue;
                    }
                    let (should_update, should_detach) = if is_material3d {
                        let upd = match &m.shader_ref {
                            ScriptAssetRef::Id(ref_id) => {
                                *ref_id == aid || m.shader_asset_id == aid
                            }
                            ScriptAssetRef::Name(mat_name) => !name.is_empty() && mat_name == &name,
                        };
                        let det = !upd
                            && matches!(
                                &m.shader_ref,
                                ScriptAssetRef::Name(mat_name)
                                    if m.shader_asset_id == aid && mat_name != &name
                            );
                        (upd, det)
                    } else {
                        let det = match &m.shader_ref {
                            ScriptAssetRef::Id(ref_id) => {
                                *ref_id == aid || m.shader_asset_id == aid
                            }
                            ScriptAssetRef::Name(mat_name) => {
                                m.shader_asset_id == aid
                                    || (owned_name_before && mat_name == &name)
                                    || removed_names.iter().any(|r| r == mat_name)
                            }
                        };
                        (false, det)
                    };
                    if should_update && is_material3d {
                        m.shader_asset_id = aid;
                        m.ubo_bytes = new_iface
                            .pack_inputs_ubo_dyn(&|k| m.uniform_values.get(k).copied());
                        m.shader_flags = new_iface.material_flags;
                        m.uses_time = new_iface.reads.uses_time;
                        m.supports_instancing = supports_instancing;
                        // Remap image and video bindings by texture slot name so
                        // reordered or replaced slots in the reloaded shader never
                        // swap textures or bind stale slots.
                        let mut old_imgs = std::mem::take(&mut m.image_bindings);
                        for (_, (slot_name, img_ref)) in old_imgs.drain_pairs() {
                            if let Some(tex) =
                                new_iface.textures.iter().find(|t| t.name == slot_name)
                            {
                                m.image_bindings.insert(tex.binding, (slot_name, img_ref));
                            }
                        }
                        let mut old_vids = std::mem::take(&mut m.video_bindings);
                        for (_, (slot_name, vid)) in old_vids.drain_pairs() {
                            if let Some(tex) =
                                new_iface.textures.iter().find(|t| t.name == slot_name)
                            {
                                m.video_bindings.insert(tex.binding, (slot_name, vid));
                            }
                        }
                    } else if should_detach {
                        // Either replaced with a non-Material3D hook shader, or a
                        // name-bound shader's alias disappeared on rename: detach so
                        // Scene3D never silently binds an incompatible or renamed shader.
                        m.shader_asset_id = u32::MAX;
                        m.shader_flags = Material3dFlags::default();
                        m.uses_time = false;
                        m.supports_instancing = false;
                        m.ubo_bytes.clear();
                    }
                }
                w.dirty_render = true;
            }
            // Recover controllers deferred or failed waiting for this shader (only when
            // the newly arrived shader is actually a compatible Material3D hook).
            if !e.initialized && is_material3d {
                let waited = e
                    .waiting_materials
                    .iter()
                    .any(|spec| spec.matches_asset(aid, &name));
                if waited {
                    e.waiting_materials
                        .retain(|spec| !spec.matches_asset(aid, &name));
                    if e.init_failed {
                        e.init_failed = false;
                        e.waiting_models.clear();
                        e.waiting_materials.clear();
                        e.last_error = None;
                    }
                }
            }
            if e.initialized && !e.init_failed {
                let matching: Vec<(String, ScriptInputValue, bool)> = e
                    .inputs
                    .iter()
                    .filter_map(|(k, v)| match v {
                        ScriptInputValue::Material3d(Some(spec)) => {
                            let matches_current = if is_material3d {
                                spec.matches_asset(aid, &name)
                            } else {
                                match spec {
                                    ScriptAssetRef::Id(ref_id) => *ref_id == aid,
                                    ScriptAssetRef::Name(n) => owned_name_before && n == &name,
                                }
                            };
                            let matches_removed = matches!(
                                spec,
                                ScriptAssetRef::Name(n)
                                    if removed_names.iter().any(|r| r == n)
                            );
                            if matches_current || matches_removed {
                                Some((k.clone(), v.clone(), matches_current))
                            } else {
                                None
                            }
                        }
                        _ => None,
                    })
                    .collect();
                if !matching.is_empty() {
                    #[cfg(feature = "scripting-luau")]
                    {
                        let mut write_err: Option<ScriptError> = None;
                        if let Some(vm) = e.vm_state.as_mut() {
                            let mut any_refreshed = false;
                            for (k, v, matches_current) in &matching {
                                let existing_matches_spec = {
                                    let w = e.world.borrow();
                                    w.input_owned_materials.get(k).copied().is_some_and(|h| {
                                        w.material_alive(h)
                                            && matches!(
                                                v,
                                                ScriptInputValue::Material3d(Some(spec))
                                                    if w.materials[h.slot as usize].shader_ref == *spec
                                            )
                                    })
                                };
                                // Preserve an existing live input-owned Material3D handle across
                                // in-place Material3D shader hot-reloads for the SAME shader ref
                                // so its uniforms, textures, and entity assignments remain intact.
                                // Rewrite when switching to a newly arrived replacement shader ref,
                                // when replaced with a non-Material3D hook, or when a name-bound
                                // alias disappeared on rename.
                                let preserve_live =
                                    *matches_current && is_material3d && existing_matches_spec;
                                if *matches_current && !is_material3d && !existing_matches_spec {
                                    // Still waiting for a compatible Material3D shader for a
                                    // deferred replacement binding; keep the prior valid handle.
                                    continue;
                                }
                                if !preserve_live
                                    && let Err(err) = vm.write_input(k, v, &e.slot_videos, &e.world)
                                {
                                    write_err = Some(err);
                                    any_refreshed = false;
                                    break;
                                }
                                any_refreshed = true;
                            }
                            if any_refreshed {
                                if vm.has_advance() {
                                    e.advance_wants_time = true;
                                    e.needs_settle_advance = true;
                                }
                                e.inputs_dirty = true;
                            }
                        }
                        if let Some(err) = write_err {
                            e.fail_runtime(err);
                            failed_ids.push(Scene3dId(entry_idx as u32));
                        }
                    }
                    #[cfg(not(feature = "scripting-luau"))]
                    {
                        e.inputs_dirty = true;
                    }
                }
            }
        }
        for fid in failed_ids {
            self.finish_entry_failure(fid);
        }
        affected
    }

    pub fn register_image_asset(&mut self, name: String, image: Rc<dyn RenderImage>) -> bool {
        if name.is_empty() {
            return false;
        }
        let new_id = image.image_identity();
        let mut reg = self.registry.borrow_mut();
        if let Some(prev_owner) = reg.image_names.remove(&name)
            && reg.image_id_to_name.get(&prev_owner).map(String::as_str) == Some(name.as_str())
        {
            reg.image_id_to_name.remove(&prev_owner);
        }
        let changed = reg
            .images
            .get(&name)
            .is_none_or(|prev| prev.image_identity() != new_id);
        reg.images.insert(name, image);
        drop(reg);
        let dirtied_any = changed && self.entries.iter().any(|e| e.alive);
        if changed {
            for e in &mut self.entries {
                if e.alive {
                    e.world.borrow_mut().dirty_render = true;
                }
            }
        }
        dirtied_any
    }

    /// Reserve a named image placeholder slot while clearing any previously decoded
    /// pixels so a subsequent ID-only [`Self::update_image_asset_by_id`] resolves
    /// name-bound materials cleanly (matching [`crate::media::MediaTable`]).
    pub fn register_image_placeholder(&mut self, asset_id: u32, name: Option<&str>) -> bool {
        let clean_name = name.filter(|n| !n.is_empty());
        let mut removed = false;
        {
            let mut reg = self.registry.borrow_mut();
            if reg.images_by_id.remove(&asset_id).is_some() {
                removed = true;
            }
            if let Some(old_name) = reg.image_id_to_name.get(&asset_id).cloned() {
                let renamed = clean_name.is_some_and(|n| n != old_name.as_str());
                if renamed {
                    reg.image_id_to_name.remove(&asset_id);
                    if reg.image_names.get(&old_name).copied() == Some(asset_id) {
                        reg.image_names.remove(&old_name);
                        if reg.images.remove(&old_name).is_some() {
                            removed = true;
                        }
                    }
                } else if reg.image_names.get(&old_name).copied() == Some(asset_id)
                    && reg.images.remove(&old_name).is_some()
                {
                    removed = true;
                }
            }
            if let Some(n) = clean_name {
                if let Some(prev_owner) = reg.image_names.insert(n.to_owned(), asset_id)
                    && prev_owner != asset_id
                    && reg.image_id_to_name.get(&prev_owner).map(String::as_str) == Some(n)
                {
                    reg.image_id_to_name.remove(&prev_owner);
                }
                reg.image_id_to_name.insert(asset_id, n.to_owned());
                if reg.images.remove(n).is_some() {
                    removed = true;
                }
            }
        }
        if removed {
            for e in &mut self.entries {
                if e.alive {
                    e.world.borrow_mut().dirty_render = true;
                }
            }
        }
        removed
    }

    /// Remove a decoded image from the Scene3D asset registry when replaced by a
    /// placeholder so live materials drop stale pixels and re-render cleanly.
    pub fn unregister_image_asset(&mut self, asset_id: u32, name: Option<&str>) -> bool {
        let clean_name = name.filter(|n| !n.is_empty());
        let mut removed = false;
        {
            let mut reg = self.registry.borrow_mut();
            if reg.images_by_id.remove(&asset_id).is_some() {
                removed = true;
            }
            if let Some(old_name) = reg.image_id_to_name.remove(&asset_id)
                && reg.image_names.get(&old_name).copied() == Some(asset_id)
            {
                reg.image_names.remove(&old_name);
                if reg.images.remove(&old_name).is_some() {
                    removed = true;
                }
            }
            if let Some(n) = clean_name {
                let owned_by_other = reg
                    .image_names
                    .get(n)
                    .copied()
                    .is_some_and(|owner| owner != asset_id);
                if !owned_by_other {
                    reg.image_names.remove(n);
                    if reg.images.remove(n).is_some() {
                        removed = true;
                    }
                }
            }
        }
        if removed {
            for e in &mut self.entries {
                if e.alive {
                    e.world.borrow_mut().dirty_render = true;
                }
            }
        }
        removed
    }

    /// Update decoded pixels for an existing `asset_id` while preserving any
    /// previously bound name alias (matching [`crate::media::MediaTable::register_image`]).
    pub fn update_image_asset_by_id(&mut self, asset_id: u32, image: Rc<dyn RenderImage>) -> bool {
        let existing_name = self
            .registry
            .borrow()
            .image_id_to_name
            .get(&asset_id)
            .cloned();
        self.register_image_asset_with_id(asset_id, existing_name, image)
    }

    pub fn register_image_asset_with_id(
        &mut self,
        asset_id: u32,
        name: Option<String>,
        image: Rc<dyn RenderImage>,
    ) -> bool {
        let new_id = image.image_identity();
        let clean_name = name.filter(|n| !n.is_empty());
        let changed = {
            let mut reg = self.registry.borrow_mut();
            let prev_name = reg.image_id_to_name.get(&asset_id).map(String::as_str);
            let same_id = reg
                .images_by_id
                .get(&asset_id)
                .is_some_and(|prev| prev.image_identity() == new_id);
            let same_name_img = match clean_name.as_deref() {
                Some(n) => {
                    reg.image_names.get(n).copied() == Some(asset_id)
                        && reg
                            .images
                            .get(n)
                            .is_some_and(|prev| prev.image_identity() == new_id)
                }
                None => true,
            };
            if same_id && prev_name == clean_name.as_deref() && same_name_img {
                return false;
            }
            let mut stale_removed = false;
            if let Some(old_name) = reg.image_id_to_name.remove(&asset_id)
                && Some(old_name.as_str()) != clean_name.as_deref()
                && reg.image_names.get(&old_name).copied() == Some(asset_id)
            {
                reg.image_names.remove(&old_name);
                if reg.images.remove(&old_name).is_some() {
                    stale_removed = true;
                }
            }
            let id_changed = !same_id;
            reg.images_by_id.insert(asset_id, Rc::clone(&image));
            let name_changed = if let Some(n) = clean_name {
                if let Some(prev_owner) = reg.image_names.insert(n.clone(), asset_id)
                    && prev_owner != asset_id
                    && reg.image_id_to_name.get(&prev_owner).map(String::as_str) == Some(n.as_str())
                {
                    reg.image_id_to_name.remove(&prev_owner);
                }
                reg.image_id_to_name.insert(asset_id, n.clone());
                let c = reg
                    .images
                    .get(&n)
                    .is_none_or(|prev| prev.image_identity() != new_id);
                reg.images.insert(n, image);
                c
            } else {
                false
            };
            stale_removed || id_changed || name_changed
        };
        let mut dirtied_any = false;
        if changed {
            for e in &mut self.entries {
                if e.alive {
                    e.world.borrow_mut().dirty_render = true;
                    dirtied_any = true;
                }
            }
        }
        dirtied_any
    }

    pub fn alloc_scene3d(
        &mut self,
        node: NodeIdx,
        owner_object_ref: Option<ObjectRef>,
    ) -> Scene3dId {
        let audio_owner_id = self.alloc_audio_owner_id();
        let mut world = Scene3dWorld::new(
            node,
            Rc::clone(&self.registry),
            Rc::clone(&self.next_gpu_mesh_id),
        );
        world.audio_owner_id = audio_owner_id;
        world.pixel_ratio = self.pixel_ratio;
        world.reduced_motion = self.reduced_motion;
        let entry = Scene3dEntry {
            alive: true,
            node,
            owner_object_ref,
            audio_owner_id,
            haptic_owner_id: 0,
            name: String::new(),
            script_asset_id: u32::MAX,
            script_asset_name: None,
            paused: false,
            time_scale: 1.0,
            resolution_scale: 1.0,
            reduce_motion_policy: Scene3dReduceMotionPolicy::Notify,
            initialized: false,
            init_failed: false,
            waiting_models: Vec::new(),
            waiting_materials: Vec::new(),
            advance_wants_time: false,
            needs_settle_advance: false,
            inputs_dirty: false,
            pixel_ratio_dirty: false,
            pending_triggers: Vec::new(),
            inputs: SharedStringMap::new(),
            slot_videos: SharedStringMap::new(),
            last_video_frames: SharedU64Map::new(),
            last_custom_material_failure_generation: 0,
            world: Rc::new(RefCell::new(world)),
            #[cfg(feature = "scripting-luau")]
            vm_state: None,
            surface: Scene3dSurfaceState::default(),
            cached_prewarm_masks: CachedPrewarmBindingMasks::default(),
            draw_count: 0,
            last_error: None,
        };
        let id = if let Some(reused) = self.free_entries.pop() {
            self.entries[reused.as_usize()] = entry;
            reused
        } else {
            let id = Scene3dId(self.entries.len() as u32);
            self.entries.push(entry);
            id
        };
        self.node_to_entry.insert(node, id);
        id
    }

    pub fn retire_scene3d(&mut self, id: Scene3dId) {
        let (node, audio_owner_id, haptic_owner_id, world_rc) = {
            let Some(e) = self.entries.get_mut(id.as_usize()) else {
                return;
            };
            if !e.alive {
                return;
            }
            let haptic_owner_id = e.haptic_owner_id;
            e.alive = false;
            e.haptic_owner_id = 0;
            e.initialized = false;
            e.init_failed = false;
            e.waiting_models.clear();
            e.waiting_materials.clear();
            e.advance_wants_time = false;
            e.needs_settle_advance = false;
            e.inputs_dirty = false;
            e.pixel_ratio_dirty = false;
            e.pending_triggers.clear();
            e.name.clear();
            e.script_asset_name = None;
            e.last_error = None;
            e.release_surface_targets();
            e.inputs.clear();
            e.slot_videos.clear();
            e.last_video_frames.clear();
            #[cfg(feature = "scripting-luau")]
            {
                e.vm_state = None;
            }
            (e.node, e.audio_owner_id, haptic_owner_id, Rc::clone(&e.world))
        };
        // Release retained CPU meshes, packed vertex/index buffers, batches, and materials.
        *world_rc.borrow_mut() = Scene3dWorld::new(
            NodeIdx::NONE,
            Rc::clone(&self.registry),
            Rc::clone(&self.next_gpu_mesh_id),
        );
        self.captured_pointers.retain(|_, (cid, ..)| *cid != id);
        self.last_pointer_positions.retain(|(_, cid), _| cid != id);
        self.pending_events.retain(|ev| ev.node != node);
        self.pending_event_bytes = self.pending_events.iter().fold(0usize, |acc, ev| {
            acc.saturating_add(script_event_bytes(&ev.name, &ev.payload))
        });
        // Drop unpublished play commands for the retired scene, preserve explicit stops,
        // and synthesize stop commands for any clips already published to the host.
        self.stop_scene_audio(audio_owner_id, node);
        self.stop_scene_haptics(id, haptic_owner_id);
        for (slot_idx, slot) in self.event_slots.iter_mut().enumerate() {
            if slot.alive && slot.owner == id {
                slot.alive = false;
                self.free_event_slots.push(slot_idx as u32);
            }
        }
        self.node_to_entry.remove(&node);
        self.free_entries.push(id);
    }

    /// Retire every live `<scene3d>` controller immediately, stopping its Luau
    /// audio processors, host audio clips, and haptics.
    pub fn retire_all(&mut self) {
        let count = self.entries.len();
        for idx in 0..count {
            if let Ok(raw) = u32::try_from(idx) {
                self.retire_scene3d(Scene3dId(raw));
            }
        }
    }

    pub fn entry(&self, id: Scene3dId) -> Option<&Scene3dEntry> {
        self.entries.get(id.as_usize()).filter(|e| e.alive)
    }

    pub fn entry_mut(&mut self, id: Scene3dId) -> Option<&mut Scene3dEntry> {
        self.entries.get_mut(id.as_usize()).filter(|e| e.alive)
    }

    pub fn alive_nodes(&self) -> Vec<(Scene3dId, NodeIdx)> {
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.alive)
            .map(|(i, e)| (Scene3dId(i as u32), e.node))
            .collect()
    }

    pub fn slot_hidden_video(&self, slot_id: u32) -> VideoId {
        self.input_slots
            .get(slot_id as usize)
            .filter(|s| s.alive)
            .map(|s| s.hidden_video)
            .unwrap_or(VideoId::NONE)
    }

    /// Returns the owning `Scene3d` node for a live `Scene3d` input slot.
    pub fn input_slot_owner_node(&self, slot_id: u32) -> Option<NodeIdx> {
        let owner = self
            .input_slots
            .get(slot_id as usize)
            .filter(|s| s.alive)?
            .owner;
        self.entries
            .get(owner.as_usize())
            .filter(|e| e.alive)
            .map(|e| e.node)
    }

    /// Invalidates the owning `Scene3d` surface when a decoded video frame arrives
    /// for a video actively rendered by that scene's materials. Returns `true` when
    /// a live rendered surface was invalidated.
    pub fn mark_video_input_dirty(&mut self, slot_id: u32) -> bool {
        if let Some(slot) = self.input_slots.get(slot_id as usize).filter(|s| s.alive)
            && slot.hidden_video.is_some()
            && let Some(e) = self.entries.get(slot.owner.as_usize()).filter(|e| e.alive)
            && e.last_video_frames.contains_key(&slot.hidden_video)
        {
            e.world.borrow_mut().dirty_render = true;
            return true;
        }
        false
    }

    /// Cancels active captured pointer(s). Returns `true` if any cancelled
    /// controller invoked `pointerCancel` or dirtied its visual state.
    pub fn pointer_cancel(&mut self, pointer_id: Option<i32>) -> bool {
        let mut to_cancel: Vec<(i32, NodeIdx, f32, f32)> = match pointer_id {
            Some(pid) => self
                .captured_pointers
                .remove(&pid)
                .map(|(_, node, lx, ly)| (pid, node, lx, ly))
                .into_iter()
                .collect(),
            None => self
                .captured_pointers
                .drain_pairs()
                .into_iter()
                .map(|(pid, (_, node, lx, ly))| (pid, node, lx, ly))
                .collect(),
        };
        crate::compact_sort::sort_by_key(&mut to_cancel, |(pid, ..)| *pid);
        let mut dirtied = false;
        for (cap_pid, node, lx, ly) in to_cancel {
            let res =
                self.dispatch_pointer_for_node(node, ScriptPointerPhase::Cancel, cap_pid, lx, ly);
            dirtied |= res.dirtied || res.captured.is_some();
        }
        match pointer_id {
            Some(pid) => {
                self.active_pointers.remove(&pid);
                self.last_pointer_positions.retain(|(p, _), _| p != pid);
            }
            None => {
                self.active_pointers.clear();
                self.last_pointer_positions.clear();
            }
        }
        dirtied
    }

    pub fn entry_for_node(&self, node: NodeIdx) -> Option<Scene3dId> {
        self.node_to_entry.get(&node)
    }

    pub fn alloc_input_slot(&mut self, owner: Scene3dId, initial: ScriptInputValue) -> u32 {
        let slot = Scene3dInputSlot {
            alive: true,
            owner,
            name: String::new(),
            value: initial,
            hidden_video: VideoId::NONE,
            created_batch: self.batch_seq,
        };
        if let Some(reused) = self.free_input_slots.pop() {
            self.input_slots[reused as usize] = slot;
            reused
        } else {
            let id = self.input_slots.len() as u32;
            self.input_slots.push(slot);
            id
        }
    }

    pub fn retire_input_slot(&mut self, slot_id: u32) -> VideoId {
        if let Some(slot) = self.input_slots.get_mut(slot_id as usize)
            && slot.alive
        {
            slot.alive = false;
            let owner = slot.owner;
            let name = std::mem::take(&mut slot.name);
            let old_val = std::mem::replace(&mut slot.value, ScriptInputValue::Number(0.0));
            let vid = std::mem::replace(&mut slot.hidden_video, VideoId::NONE);
            self.free_input_slots.push(slot_id);
            // Skip scanning surviving slots when the owning Scene3d node was already
            // retired (e.g. during BFS subtree teardown) so bulk drops stay O(N).
            if !self.entries.get(owner.as_usize()).is_some_and(|e| e.alive) {
                return vid;
            }
            if vid.is_some()
                && let Some(e) = self.entries.get_mut(owner.as_usize()).filter(|e| e.alive)
            {
                e.last_video_frames.remove(&vid);
                let mut w = e.world.borrow_mut();
                w.clear_video_id_tokens(vid);
                for m in &mut w.materials {
                    if m.alive {
                        m.video_bindings.retain(|_, (_, v)| *v != vid);
                    }
                }
                w.dirty_render = true;
            }
            self.restore_or_clear_input_binding(owner, slot_id, &name, &old_val);
            return vid;
        }
        VideoId::NONE
    }

    fn restore_or_clear_input_binding(
        &mut self,
        owner: Scene3dId,
        departed_slot_id: u32,
        old_name: &str,
        old_val: &ScriptInputValue,
    ) {
        if old_name.is_empty() || !self.entries.get(owner.as_usize()).is_some_and(|e| e.alive) {
            return;
        }
        let surviving = self
            .input_slots
            .iter()
            .enumerate()
            .rev()
            .find(|&(idx, s)| {
                idx != departed_slot_id as usize
                    && s.alive
                    && s.owner == owner
                    && s.name == old_name
            })
            .map(|(_, s)| (s.value.clone(), s.hidden_video));
        if let Some((surv_val, surv_video)) = surviving {
            if let Some(e) = self.entries.get_mut(owner.as_usize()).filter(|e| e.alive) {
                e.pending_triggers.retain(|t| t != old_name);
                if surv_video.is_some() {
                    e.slot_videos.insert(old_name.to_owned(), surv_video);
                } else {
                    e.slot_videos.remove(old_name);
                    e.world.borrow_mut().clear_video_input(old_name);
                }
                if !matches!(surv_val, ScriptInputValue::Material3d(_)) {
                    let mut w = e.world.borrow_mut();
                    if let Some(old_h) = w.input_owned_materials.remove(old_name) {
                        w.destroy_material(old_h);
                    }
                }
                if matches!(surv_val, ScriptInputValue::Trigger(_)) {
                    // Preserve surviving trigger metadata without spuriously firing it.
                    e.inputs.insert(old_name.to_owned(), surv_val);
                    let mut failed = false;
                    if !matches!(old_val, ScriptInputValue::Trigger(_)) {
                        #[cfg(feature = "scripting-luau")]
                        if let Some(vm) = e.vm_state.as_mut() {
                            if let Err(err) = vm.clear_input(old_name, &e.world) {
                                e.fail_runtime(err);
                                failed = true;
                            } else if e.initialized && !e.init_failed && vm.has_advance() {
                                e.advance_wants_time = true;
                                e.needs_settle_advance = true;
                            }
                        }
                        if !failed {
                            e.inputs_dirty = true;
                            e.world.borrow_mut().dirty_render = true;
                        }
                    }
                    if failed {
                        self.finish_entry_failure(owner);
                    }
                    return;
                }
            }
            self.apply_input_value(owner, old_name, surv_val, false, false);
            return;
        }
        if let Some(e) = self.entries.get_mut(owner.as_usize()).filter(|e| e.alive) {
            e.pending_triggers.retain(|t| t != old_name);
            e.slot_videos.remove(old_name);
            e.inputs.remove(old_name);
            if !e.initialized
                && e.init_failed
                && (!e.waiting_models.is_empty() || !e.waiting_materials.is_empty())
                && matches!(
                    old_val,
                    ScriptInputValue::Model3d(_) | ScriptInputValue::Material3d(_)
                )
            {
                e.init_failed = false;
                e.waiting_models.clear();
                e.waiting_materials.clear();
                e.last_error = None;
            }
            {
                let mut w = e.world.borrow_mut();
                w.clear_video_input(old_name);
                let old_mat = w.input_owned_materials.remove(old_name);
                if let Some(old_h) = old_mat {
                    w.destroy_material(old_h);
                }
            }
            // Triggers never write fields onto the Luau controller table; clearing
            // their name must not erase the controller's own trigger function.
            let mut failed = false;
            if !matches!(old_val, ScriptInputValue::Trigger(_)) {
                #[cfg(feature = "scripting-luau")]
                if let Some(vm) = e.vm_state.as_mut() {
                    if let Err(err) = vm.clear_input(old_name, &e.world) {
                        e.fail_runtime(err);
                        failed = true;
                    } else if e.initialized && !e.init_failed && vm.has_advance() {
                        e.advance_wants_time = true;
                        e.needs_settle_advance = true;
                    }
                }
                if !failed {
                    e.inputs_dirty = true;
                    e.world.borrow_mut().dirty_render = true;
                }
            }
            if failed {
                self.finish_entry_failure(owner);
            }
        }
    }

    pub fn set_slot_hidden_video(&mut self, slot_id: u32, video_id: VideoId) {
        let (owner, name, old_vid) = {
            let Some(slot) = self.input_slots.get_mut(slot_id as usize) else {
                return;
            };
            if !slot.alive {
                return;
            }
            let old = slot.hidden_video;
            slot.hidden_video = video_id;
            (slot.owner, slot.name.clone(), old)
        };
        if let Some(e) = self.entries.get_mut(owner.as_usize()).filter(|e| e.alive) {
            // Unchanged hidden video binding (e.g. rewriting the same video asset):
            // leave cached Luau video tokens and reactive update state untouched.
            if old_vid == video_id
                && (name.is_empty()
                    || (video_id.is_some() && e.slot_videos.get(&name).copied() == Some(video_id))
                    || (!video_id.is_some() && !e.slot_videos.contains_key(&name)))
            {
                return;
            }
            if old_vid.is_some() && old_vid != video_id {
                e.last_video_frames.remove(&old_vid);
                let mut w = e.world.borrow_mut();
                w.clear_video_id_tokens(old_vid);
                for m in &mut w.materials {
                    if m.alive {
                        m.video_bindings.retain(|_, (_, v)| *v != old_vid);
                    }
                }
                w.dirty_render = true;
            }
            if !name.is_empty() {
                if video_id.is_some() {
                    e.slot_videos.insert(name.clone(), video_id);
                } else {
                    e.slot_videos.remove(&name);
                    e.world.borrow_mut().clear_video_input(&name);
                }
                if e.initialized
                    && !e.init_failed
                    && let Some(val) = e.inputs.get(&name).cloned()
                    && matches!(val, ScriptInputValue::Video(_))
                {
                    let mut failed = false;
                    #[cfg(feature = "scripting-luau")]
                    if let Some(vm) = e.vm_state.as_mut() {
                        if let Err(err) = vm.write_input(&name, &val, &e.slot_videos, &e.world) {
                            e.fail_runtime(err);
                            failed = true;
                        } else if vm.has_advance() {
                            e.advance_wants_time = true;
                            e.needs_settle_advance = true;
                        }
                    }
                    if !failed {
                        e.inputs_dirty = true;
                        e.world.borrow_mut().dirty_render = true;
                    } else {
                        self.finish_entry_failure(owner);
                    }
                }
            }
        }
    }

    pub fn alloc_event_slot(&mut self, owner: Scene3dId) -> u32 {
        let slot = Scene3dEventSlotEntry {
            alive: true,
            owner,
            name: String::new(),
            payload_kind: 0,
        };
        if let Some(reused) = self.free_event_slots.pop() {
            self.event_slots[reused as usize] = slot;
            reused
        } else {
            let id = self.event_slots.len() as u32;
            self.event_slots.push(slot);
            id
        }
    }

    pub fn retire_event_slot(&mut self, slot_id: u32) {
        if let Some(slot) = self.event_slots.get_mut(slot_id as usize)
            && slot.alive
        {
            slot.alive = false;
            self.free_event_slots.push(slot_id);
        }
    }

    pub fn set_event_slot_property(
        &mut self,
        slot_id: u32,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let Some(slot) = self.event_slots.get_mut(slot_id as usize) else {
            return false;
        };
        if !slot.alive {
            return false;
        }
        match (property, value) {
            (PROP_COMPONENT_NAME, BorrowedValue::Text(name)) => {
                if slot.name != name {
                    slot.name = name.to_owned();
                    return true;
                }
            }
            (PROP_SCENE3D_EVENT_PAYLOAD_KIND, BorrowedValue::Unsigned(k)) => {
                let k = (k & 0xFF) as u8;
                if slot.payload_kind != k {
                    slot.payload_kind = k;
                    return true;
                }
            }
            _ => {}
        }
        false
    }

    pub fn set_property(&mut self, id: Scene3dId, property: u16, value: BorrowedValue<'_>) -> bool {
        let resolved_script = if property == PROP_SCENE3D_SCRIPT_ASSET_ID {
            Some(match value {
                BorrowedValue::Unsigned(v) => (v, None),
                BorrowedValue::Asset(name) | BorrowedValue::Text(name) => (
                    self.script_names.get(name).unwrap_or(u32::MAX),
                    Some(name.to_owned()),
                ),
                _ => return false,
            })
        } else {
            None
        };
        if let Some((aid, opt_name)) = resolved_script {
            let changed = {
                let Some(e) = self.entries.get_mut(id.as_usize()).filter(|e| e.alive) else {
                    return false;
                };
                let c = e.script_asset_id != aid || e.script_asset_name != opt_name;
                e.script_asset_id = aid;
                e.script_asset_name = opt_name;
                c
            };
            if changed {
                let old_info = self
                    .entries
                    .get(id.as_usize())
                    .map(|e| (e.node, e.audio_owner_id, e.haptic_owner_id, Rc::clone(&e.world)));
                let new_audio_owner = self.alloc_audio_owner_id();
                if let Some((owner_node, old_audio_owner, old_haptic_owner, world_rc)) = old_info {
                    self.stop_scene_audio(old_audio_owner, owner_node);
                    self.stop_scene_haptics(id, old_haptic_owner);
                    let mut w = world_rc.borrow_mut();
                    let (env, exp, tm, sm, width, height, pr, rm) = (
                        w.environment,
                        w.exposure,
                        w.tone_mapping,
                        w.shadow_mode,
                        w.width,
                        w.height,
                        w.pixel_ratio,
                        w.reduced_motion,
                    );
                    *w = Scene3dWorld::new(
                        owner_node,
                        Rc::clone(&self.registry),
                        Rc::clone(&self.next_gpu_mesh_id),
                    );
                    w.audio_owner_id = new_audio_owner;
                    w.environment = env;
                    w.exposure = exp;
                    w.tone_mapping = tm;
                    w.shadow_mode = sm;
                    w.width = width;
                    w.height = height;
                    w.pixel_ratio = pr;
                    w.reduced_motion = rm;
                }
                if let Some(e) = self.entries.get_mut(id.as_usize()) {
                    e.audio_owner_id = new_audio_owner;
                    e.initialized = false;
                    e.init_failed = false;
                    e.waiting_models.clear();
                    e.waiting_materials.clear();
                    e.advance_wants_time = false;
                    e.needs_settle_advance = false;
                    e.pixel_ratio_dirty = false;
                    e.pending_triggers.clear();
                    e.last_error = None;
                    e.release_surface_targets();
                    e.last_video_frames.clear();
                    #[cfg(feature = "scripting-luau")]
                    {
                        e.vm_state = None;
                    }
                }
                self.captured_pointers.retain(|_, (cid, ..)| *cid != id);
                self.last_pointer_positions.retain(|(_, cid), _| cid != id);
            }
            return changed;
        }
        let Some(e) = self.entries.get_mut(id.as_usize()).filter(|e| e.alive) else {
            return false;
        };
        let mut w = e.world.borrow_mut();
        match (property, value) {
            (PROP_COMPONENT_NAME, BorrowedValue::Text(name)) => {
                if e.name != name {
                    e.name = name.to_owned();
                    return true;
                }
            }
            (PROP_SCENE3D_PAUSED, BorrowedValue::Bool(b)) => {
                if e.paused != b {
                    e.paused = b;
                    w.dirty_render = true;
                    return true;
                }
            }
            (PROP_SCENE3D_PAUSED, BorrowedValue::Unsigned(v)) => {
                let b = v != 0;
                if e.paused != b {
                    e.paused = b;
                    w.dirty_render = true;
                    return true;
                }
            }
            (PROP_SCENE3D_TIME_SCALE, BorrowedValue::Number(v)) if v.is_finite() => {
                let clamped = v.clamp(0.0, 4.0);
                if (e.time_scale - clamped).abs() > 1e-6 {
                    e.time_scale = clamped;
                    w.dirty_render = true;
                    return true;
                }
            }
            (PROP_SCENE3D_ENVIRONMENT_PRESET, BorrowedValue::Unsigned(v)) => {
                let preset = Model3dEnvironmentPreset::from_u32(v);
                if w.environment != preset {
                    w.environment = preset;
                    w.dirty_render = true;
                    return true;
                }
            }
            (PROP_SCENE3D_EXPOSURE, BorrowedValue::Number(v)) if v.is_finite() => {
                let exp = v.clamp(0.05, 8.0);
                if (w.exposure - exp).abs() > 1e-6 {
                    w.exposure = exp;
                    w.dirty_render = true;
                    return true;
                }
            }
            (PROP_SCENE3D_TONE_MAPPING, BorrowedValue::Unsigned(v)) => {
                let tm = Model3dToneMapping::from_u32(v);
                if w.tone_mapping != tm {
                    w.tone_mapping = tm;
                    w.dirty_render = true;
                    return true;
                }
            }
            (PROP_SCENE3D_SHADOW_MODE, BorrowedValue::Unsigned(v)) => {
                let sm = Scene3dShadowMode::from_u32(v);
                if w.shadow_mode != sm {
                    w.shadow_mode = sm;
                    w.dirty_render = true;
                    return true;
                }
            }
            (PROP_SCENE3D_RESOLUTION_SCALE, BorrowedValue::Number(v)) if v.is_finite() => {
                let rs = v.clamp(0.25, 2.0);
                if (e.resolution_scale - rs).abs() > 1e-6 {
                    e.resolution_scale = rs;
                    w.dirty_render = true;
                    return true;
                }
            }
            (PROP_SCENE3D_REDUCE_MOTION_POLICY, BorrowedValue::Unsigned(v)) => {
                let pol = Scene3dReduceMotionPolicy::from_u32(v);
                if e.reduce_motion_policy != pol {
                    e.reduce_motion_policy = pol;
                    w.dirty_render = true;
                    return true;
                }
            }
            _ => {}
        }
        false
    }

    pub fn set_input_property(
        &mut self,
        slot_id: u32,
        property: u16,
        value: BorrowedValue<'_>,
        tree: &TreeTable,
    ) -> bool {
        let Some(slot) = self.input_slots.get_mut(slot_id as usize) else {
            return false;
        };
        if !slot.alive {
            return false;
        }
        let mut prev_name: Option<String> = None;
        let changed = match (property, value) {
            (PROP_COMPONENT_NAME, BorrowedValue::Text(name)) => {
                if slot.name != name {
                    if !slot.name.is_empty() {
                        prev_name = Some(slot.name.clone());
                    }
                    slot.name = name.to_owned();
                    true
                } else {
                    false
                }
            }
            (PROP_CUSTOM_NUMBER_VALUE, BorrowedValue::Number(v)) => {
                let next = ScriptInputValue::Number(f64::from(v));
                let c = slot.value != next;
                slot.value = next;
                c
            }
            (PROP_CUSTOM_BOOL_VALUE, BorrowedValue::Bool(v)) => {
                let next = ScriptInputValue::Bool(v);
                let c = slot.value != next;
                slot.value = next;
                c
            }
            (PROP_CUSTOM_STRING_VALUE, BorrowedValue::Text(s)) => {
                let next = ScriptInputValue::String(s.to_owned());
                let c = slot.value != next;
                slot.value = next;
                c
            }
            (PROP_CUSTOM_COLOR_VALUE, BorrowedValue::Color(c)) => {
                let next = ScriptInputValue::Color(c);
                let ch = slot.value != next;
                slot.value = next;
                ch
            }
            (PROP_SCRIPT_INPUT_ARTBOARD_ID, BorrowedValue::Asset(name)) => {
                let next = if name.is_empty() {
                    ScriptInputValue::Artboard(None)
                } else {
                    ScriptInputValue::Artboard(Some(name.to_owned()))
                };
                let ch = slot.value != next;
                slot.value = next;
                ch
            }
            (
                PROP_SCRIPT_INPUT_IMAGE_ASSET_ID,
                BorrowedValue::Asset(name) | BorrowedValue::Text(name),
            ) => {
                let next = if name.is_empty() {
                    ScriptInputValue::Image(None)
                } else {
                    ScriptInputValue::Image(Some(ScriptAssetRef::Name(name.to_owned())))
                };
                let ch = slot.value != next;
                slot.value = next;
                ch
            }
            (PROP_SCRIPT_INPUT_IMAGE_ASSET_ID, BorrowedValue::Unsigned(aid)) => {
                let next = if aid == u32::MAX {
                    ScriptInputValue::Image(None)
                } else {
                    ScriptInputValue::Image(Some(ScriptAssetRef::Id(aid)))
                };
                let ch = slot.value != next;
                slot.value = next;
                ch
            }
            (
                PROP_SCRIPT_INPUT_VIDEO_ASSET_ID,
                BorrowedValue::Asset(name) | BorrowedValue::Text(name),
            ) => {
                let next = if name.is_empty() {
                    ScriptInputValue::Video(None)
                } else {
                    ScriptInputValue::Video(Some(ScriptAssetRef::Name(name.to_owned())))
                };
                let ch = slot.value != next;
                slot.value = next;
                ch
            }
            (PROP_SCRIPT_INPUT_VIDEO_ASSET_ID, BorrowedValue::Unsigned(aid)) => {
                let next = if aid == u32::MAX {
                    ScriptInputValue::Video(None)
                } else {
                    ScriptInputValue::Video(Some(ScriptAssetRef::Id(aid)))
                };
                let ch = slot.value != next;
                slot.value = next;
                ch
            }
            (
                PROP_SCRIPT_INPUT_MODEL3D_ASSET_ID,
                BorrowedValue::Asset(name) | BorrowedValue::Text(name),
            ) => {
                let next = if name.is_empty() {
                    ScriptInputValue::Model3d(None)
                } else {
                    ScriptInputValue::Model3d(Some(ScriptAssetRef::Name(name.to_owned())))
                };
                let ch = slot.value != next;
                slot.value = next;
                ch
            }
            (PROP_SCRIPT_INPUT_MODEL3D_ASSET_ID, BorrowedValue::Unsigned(aid)) => {
                let next = if aid == u32::MAX {
                    ScriptInputValue::Model3d(None)
                } else {
                    ScriptInputValue::Model3d(Some(ScriptAssetRef::Id(aid)))
                };
                let ch = slot.value != next;
                slot.value = next;
                ch
            }
            (
                PROP_SCRIPT_INPUT_MATERIAL3D_ASSET_ID,
                BorrowedValue::Asset(name) | BorrowedValue::Text(name),
            ) => {
                let next = if name.is_empty() {
                    ScriptInputValue::Material3d(None)
                } else {
                    ScriptInputValue::Material3d(Some(ScriptAssetRef::Name(name.to_owned())))
                };
                let ch = slot.value != next;
                slot.value = next;
                ch
            }
            (PROP_SCRIPT_INPUT_MATERIAL3D_ASSET_ID, BorrowedValue::Unsigned(aid)) => {
                let next = if aid == u32::MAX {
                    ScriptInputValue::Material3d(None)
                } else {
                    ScriptInputValue::Material3d(Some(ScriptAssetRef::Id(aid)))
                };
                let ch = slot.value != next;
                slot.value = next;
                ch
            }
            (PROP_CUSTOM_TRIGGER_VALUE, BorrowedValue::Unsigned(v)) => {
                let next = ScriptInputValue::Trigger(v);
                let ch = slot.value != next;
                slot.value = next;
                ch
            }
            (PROP_CUSTOM_TRIGGER_VALUE, BorrowedValue::Number(v)) => {
                let next = ScriptInputValue::Trigger(v as u32);
                let ch = slot.value != next;
                slot.value = next;
                ch
            }
            _ => false,
        };
        if changed {
            let owner = slot.owner;
            let name = slot.name.clone();
            let val = slot.value.clone();
            let hidden_video = slot.hidden_video;
            let created_batch = slot.created_batch;
            if let Some(old_name) = prev_name {
                self.restore_or_clear_input_binding(owner, slot_id, &old_name, &val);
            }
            if !name.is_empty() {
                if hidden_video.is_some()
                    && let Some(e) = self.entries.get_mut(owner.as_usize()).filter(|e| e.alive)
                {
                    e.slot_videos.insert(name.clone(), hidden_video);
                }
                let is_trigger_write =
                    property == PROP_CUSTOM_TRIGGER_VALUE && created_batch != self.batch_seq;
                let is_awake = self
                    .entries
                    .get(owner.as_usize())
                    .filter(|e| e.alive && tree.is_idx_alive(e.node))
                    .is_some_and(|e| {
                        !tree.any_in_ancestry_has_flag(
                            e.node,
                            NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0),
                        )
                    });
                self.apply_input_value(owner, &name, val, is_trigger_write, is_awake);
            }
        }
        changed
    }

    fn apply_input_value(
        &mut self,
        id: Scene3dId,
        name: &str,
        value: ScriptInputValue,
        fire_trigger: bool,
        is_awake: bool,
    ) {
        let Some(e) = self.entries.get_mut(id.as_usize()).filter(|e| e.alive) else {
            return;
        };
        if let ScriptInputValue::Trigger(v) = value {
            let prev = match e.inputs.get(name) {
                Some(ScriptInputValue::Trigger(p)) => *p,
                _ => 0,
            };
            e.inputs
                .insert(name.to_owned(), ScriptInputValue::Trigger(v));
            if fire_trigger && v != prev && !e.init_failed {
                if !e.initialized || !is_awake {
                    // Sleeping/collapsed or not-yet-initialized scenes must not run
                    // callbacks yet; defer until initialization and wake-up.
                    if e.pending_triggers.len() < MAX_PENDING_SCENE3D_TRIGGERS {
                        e.pending_triggers.push(name.to_owned());
                    }
                    e.world.borrow_mut().dirty_render = true;
                    return;
                }
                let mut failed_trigger = false;
                #[cfg(feature = "scripting-luau")]
                if let Some(vm) = e.vm_state.as_mut() {
                    match vm.call_trigger(name, &e.world) {
                        Ok(()) => {
                            if vm.has_advance() {
                                e.advance_wants_time = true;
                                e.needs_settle_advance = true;
                            }
                        }
                        Err(err) => {
                            e.last_error = Some(err);
                            e.init_failed = true;
                            e.advance_wants_time = false;
                            e.needs_settle_advance = false;
                            e.pending_triggers.clear();
                            failed_trigger = true;
                        }
                    }
                    e.world.borrow_mut().dirty_render = true;
                }
                if failed_trigger {
                    self.finish_entry_failure(id);
                } else {
                    self.collect_entry_queues(id);
                }
            }
            return;
        }
        e.inputs.insert(name.to_owned(), value.clone());
        // Rearm initialization if the controller previously failed waiting on a
        // missing model or material and the author updated/replaced that binding.
        if !e.initialized
            && e.init_failed
            && (!e.waiting_models.is_empty() || !e.waiting_materials.is_empty())
            && matches!(
                value,
                ScriptInputValue::Model3d(_) | ScriptInputValue::Material3d(_)
            )
        {
            e.init_failed = false;
            e.waiting_models.clear();
            e.waiting_materials.clear();
            e.last_error = None;
        }
        if e.initialized && !e.init_failed {
            // Defer reactive update when rebinding a nonempty Model3d/Material3d
            // input to an asset that has not been registered yet; keep the prior
            // live Luau handle intact until `sync_model_asset` / `sync_shader_asset`
            // delivers the replacement asset and resumes `update(self)`.
            let unresolved_asset = {
                let reg = self.registry.borrow();
                match &value {
                    ScriptInputValue::Model3d(Some(spec)) => reg.resolve_model(spec).is_none(),
                    ScriptInputValue::Material3d(Some(spec)) => {
                        reg.resolve_material3d_shader(spec).is_none()
                    }
                    _ => false,
                }
            };
            if unresolved_asset {
                return;
            }
            let mut failed = false;
            #[cfg(feature = "scripting-luau")]
            if let Some(vm) = e.vm_state.as_mut() {
                if let Err(err) = vm.write_input(name, &value, &e.slot_videos, &e.world) {
                    e.fail_runtime(err);
                    failed = true;
                } else if vm.has_advance() {
                    e.advance_wants_time = true;
                    e.needs_settle_advance = true;
                }
            }
            if !failed {
                e.inputs_dirty = true;
                e.world.borrow_mut().dirty_render = true;
            } else {
                self.finish_entry_failure(id);
            }
        }
    }

    fn entry_missing_bound_assets(
        e: &Scene3dEntry,
        reg: &Scene3dAssetRegistry,
    ) -> (Vec<ScriptAssetRef>, Vec<ScriptAssetRef>) {
        let mut missing_models = Vec::new();
        let mut missing_materials = Vec::new();
        for val in e.inputs.values() {
            match val {
                ScriptInputValue::Model3d(Some(r)) if reg.resolve_model(r).is_none() => {
                    if !missing_models.iter().any(|m| m == r) {
                        missing_models.push(r.clone());
                    }
                }
                ScriptInputValue::Material3d(Some(r))
                    if reg.resolve_material3d_shader(r).is_none() =>
                {
                    if !missing_materials.iter().any(|m| m == r) {
                        missing_materials.push(r.clone());
                    }
                }
                _ => {}
            }
        }
        (missing_models, missing_materials)
    }

    /// Updates `waiting_models`/`waiting_materials` on uninitialized `<scene3d>` entries
    /// whose declared `ScriptInputModel3d`/`ScriptInputMaterial3d` assets are not yet
    /// registered so init-only controllers defer safely until late assets arrive.
    pub fn refresh_waiting_bound_assets(&mut self) {
        let reg = self.registry.borrow();
        for e in &mut self.entries {
            if !e.alive
                || e.initialized
                || e.init_failed
                || e.script_asset_id == u32::MAX
                || !self.scripts.contains_key(&e.script_asset_id)
            {
                continue;
            }
            let (wm, wmat) = Self::entry_missing_bound_assets(e, &reg);
            e.waiting_models = wm;
            e.waiting_materials = wmat;
        }
    }

    #[inline]
    fn entry_is_awake(node: NodeIdx, tree: &TreeTable) -> bool {
        tree.is_idx_alive(node)
            && !tree.any_in_ancestry_has_flag(
                node,
                NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0),
            )
    }

    /// Returns `true` if any live awake `<scene3d>` entry is ready to instantiate.
    pub fn has_pending_instantiation(&self, tree: &TreeTable) -> bool {
        let reg = self.registry.borrow();
        self.entries.iter().any(|e| {
            if !e.alive
                || e.initialized
                || e.init_failed
                || !Self::entry_is_awake(e.node, tree)
                || e.script_asset_id == u32::MAX
                || !self.scripts.contains_key(&e.script_asset_id)
            {
                return false;
            }
            let (wm, wmat) = Self::entry_missing_bound_assets(e, &reg);
            wm.is_empty() && wmat.is_empty()
        })
    }

    /// Returns `(Scene3dId, NodeIdx)` pairs for all awake entries ready to instantiate.
    pub fn pending_instantiation_nodes(&self, tree: &TreeTable) -> Vec<(Scene3dId, NodeIdx)> {
        let reg = self.registry.borrow();
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                if !e.alive
                    || e.initialized
                    || e.init_failed
                    || !Self::entry_is_awake(e.node, tree)
                    || e.script_asset_id == u32::MAX
                    || !self.scripts.contains_key(&e.script_asset_id)
                {
                    return false;
                }
                let (wm, wmat) = Self::entry_missing_bound_assets(e, &reg);
                wm.is_empty() && wmat.is_empty()
            })
            .map(|(i, e)| (Scene3dId(i as u32), e.node))
            .collect()
    }

    /// Synchronizes solved logical dimensions into an uninitialized `<scene3d>` world
    /// before `factory`, `init`, and the initial `update` execute.
    pub fn sync_initial_size(&mut self, id: Scene3dId, width: f32, height: f32) {
        if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
            return;
        }
        if let Some(e) = self.entries.get_mut(id.as_usize()).filter(|e| e.alive) {
            let mut w = e.world.borrow_mut();
            w.width = width;
            w.height = height;
        }
    }

    /// Instantiate any live awake `<scene3d>` entries whose script asset and declared
    /// model/material inputs are registered and not yet initialized (invoked after
    /// asset sync, at the end of an `NXCB` batch, and before stepping). Returns
    /// the number of controllers attempted.
    pub fn instantiate_pending(&mut self, tree: &TreeTable) -> usize {
        self.refresh_waiting_bound_assets();
        let pending: Vec<Scene3dId> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                e.alive
                    && !e.initialized
                    && !e.init_failed
                    && Self::entry_is_awake(e.node, tree)
                    && e.waiting_models.is_empty()
                    && e.waiting_materials.is_empty()
                    && e.script_asset_id != u32::MAX
                    && self.scripts.contains_key(&e.script_asset_id)
            })
            .map(|(i, _)| Scene3dId(i as u32))
            .collect();
        let count = pending.len();
        for sid in pending {
            let _ = self.instantiate_entry(sid);
        }
        count
    }

    fn instantiate_entry(&mut self, id: Scene3dId) -> Result<(), ScriptError> {
        let (script_id, inputs_snapshot, slot_videos_snapshot, world_rc, node) = {
            let Some(e) = self.entries.get(id.as_usize()).filter(|e| e.alive) else {
                return Err(ScriptError::Runtime("dead Scene3d entry".into()));
            };
            (
                e.script_asset_id,
                e.inputs.clone(),
                e.slot_videos.clone(),
                Rc::clone(&e.world),
                e.node,
            )
        };
        let (asset_name, asset_bytecode) = {
            let Some(asset) = self.scripts.get_mut(&script_id) else {
                return Err(ScriptError::MissingAsset(script_id));
            };
            let decoded = asset
                .decoded_bytecode
                .get_or_insert_with(|| Self::decode_script_bytecode(&asset.raw_bytecode));
            (asset.name.clone(), decoded.clone())
        };
        let _ = (node, &inputs_snapshot, &slot_videos_snapshot, &world_rc);
        #[cfg(not(feature = "scripting-luau"))]
        {
            let _ = (&asset_name, &asset_bytecode);
            if let Some(e) = self.entries.get_mut(id.as_usize()) {
                e.init_failed = true;
                e.last_error = Some(ScriptError::Unsupported);
            }
            Err(ScriptError::Unsupported)
        }
        #[cfg(feature = "scripting-luau")]
        {
            // Release any prior procedural meshes and cached instance batches retained on this surface before resetting world.
            if let Some(e) = self.entries.get_mut(id.as_usize()) {
                let w = world_rc.borrow();
                for m in &w.meshes {
                    if m.gpu_mesh_id != 0 && m.gpu_mesh_id != CONTACT_SHADOW_MESH_ID {
                        e.surface.invalidate_procedural_mesh(m.gpu_mesh_id);
                    }
                }
                for b in &w.batches {
                    if b.gpu_batch_id != 0 {
                        e.surface.invalidate_instance_batch(b.gpu_batch_id);
                    }
                }
            }
            // Reset world cleanly on fresh instantiation/hot-reload while preserving viewport & env.
            {
                let mut w = world_rc.borrow_mut();
                let (audio_owner_id, env, exp, tm, sm, width, height, pr, rm) = (
                    w.audio_owner_id,
                    w.environment,
                    w.exposure,
                    w.tone_mapping,
                    w.shadow_mode,
                    w.width,
                    w.height,
                    w.pixel_ratio,
                    w.reduced_motion,
                );
                *w = Scene3dWorld::new(
                    node,
                    Rc::clone(&self.registry),
                    Rc::clone(&self.next_gpu_mesh_id),
                );
                w.audio_owner_id = audio_owner_id;
                w.environment = env;
                w.exposure = exp;
                w.tone_mapping = tm;
                w.shadow_mode = sm;
                w.width = width;
                w.height = height;
                w.pixel_ratio = pr;
                w.reduced_motion = rm;
                w.recording_missing_assets = true;
            }
            match luau_bindings::Scene3dVmState::instantiate(
                &asset_name,
                &asset_bytecode,
                &inputs_snapshot,
                &slot_videos_snapshot,
                Rc::clone(&world_rc),
                Rc::clone(&self.step_budget),
                self.deterministic_seed,
                self.audio_installer.as_ref(),
            ) {
                Ok(mut vm_state) => {
                    // Run reactive `update(self)` once right after `init` (matching RealityView).
                    let update_res = vm_state.call_update(&world_rc);
                    let (wm, wmat) = {
                        let mut w = world_rc.borrow_mut();
                        w.recording_missing_assets = false;
                        (
                            std::mem::take(&mut w.missing_models),
                            std::mem::take(&mut w.missing_materials),
                        )
                    };
                    let has_advance = vm_state.has_advance();
                    if let Some(e) = self.entries.get_mut(id.as_usize()) {
                        e.vm_state = Some(vm_state);
                        e.initialized = true;
                        e.inputs_dirty = false;
                        e.pixel_ratio_dirty = false;
                        e.last_video_frames.clear();
                        match &update_res {
                            Ok(()) => {
                                e.init_failed = false;
                                e.waiting_models.clear();
                                e.waiting_materials.clear();
                                e.advance_wants_time = has_advance;
                                e.needs_settle_advance = has_advance;
                                e.last_error = None;
                            }
                            Err(err) => {
                                e.init_failed = true;
                                e.pending_triggers.clear();
                                if let Some(vm) = e.vm_state.as_mut() {
                                    vm.dispose_audio();
                                }
                                if !wm.is_empty() || !wmat.is_empty() {
                                    e.initialized = false;
                                    e.vm_state = None;
                                }
                                e.waiting_models = wm;
                                e.waiting_materials = wmat;
                                e.advance_wants_time = false;
                                e.needs_settle_advance = false;
                                e.last_error = Some(err.clone());
                            }
                        }
                    }
                    if update_res.is_ok() {
                        self.collect_entry_queues(id);
                    } else {
                        // Discard events/audio/haptics queued during a failed initialization
                        // attempt so retrying after late asset arrival never duplicates them.
                        let mut w = world_rc.borrow_mut();
                        w.pending_emits.clear();
                        w.pending_emit_bytes = 0;
                        w.pending_audio.clear();
                        w.pending_audio_bytes = 0;
                        w.pending_haptics.clear();
                        drop(w);
                        let haptic_owner = self
                            .entries
                            .get(id.as_usize())
                            .map_or(0, |e| e.haptic_owner_id);
                        self.stop_scene_haptics(id, haptic_owner);
                    }
                    update_res
                }
                Err(err) => {
                    let (wm, wmat) = {
                        let mut w = world_rc.borrow_mut();
                        w.recording_missing_assets = false;
                        w.pending_emits.clear();
                        w.pending_emit_bytes = 0;
                        w.pending_audio.clear();
                        w.pending_audio_bytes = 0;
                        w.pending_haptics.clear();
                        (
                            std::mem::take(&mut w.missing_models),
                            std::mem::take(&mut w.missing_materials),
                        )
                    };
                    let mut haptic_owner = 0;
                    if let Some(e) = self.entries.get_mut(id.as_usize()) {
                        haptic_owner = e.haptic_owner_id;
                        e.vm_state = None;
                        e.initialized = false;
                        e.init_failed = true;
                        e.waiting_models = wm;
                        e.waiting_materials = wmat;
                        e.advance_wants_time = false;
                        e.needs_settle_advance = false;
                        e.last_error = Some(err.clone());
                    }
                    self.stop_scene_haptics(id, haptic_owner);
                    Err(err)
                }
            }
        }
    }

    fn collect_entry_queues(&mut self, id: Scene3dId) {
        let (node, object, drained_emits, drained_audio, drained_haptics) = {
            let Some(e) = self.entries.get(id.as_usize()).filter(|e| e.alive) else {
                return;
            };
            let mut w = e.world.borrow_mut();
            w.pending_emit_bytes = 0;
            w.pending_audio_bytes = 0;
            (
                e.node,
                e.owner_object_ref,
                std::mem::take(&mut w.pending_emits),
                std::mem::take(&mut w.pending_audio),
                std::mem::take(&mut w.pending_haptics),
            )
        };
        if !drained_haptics.is_empty() {
            if !self.pending_haptics.contains_key(&id) {
                self.pending_haptic_order.push(id);
            }
            if let Some(queue) = self.pending_haptics.get_or_default(id) {
                for req in drained_haptics {
                    push_coalesced_script_haptic(queue, req);
                }
            }
        }
        let mut limit_err: Option<String> = None;
        for (name, payload) in drained_emits {
            // Honor declared Scene3dEventSlot payload kinds when a matching port exists
            // on this Scene3D node (0 = None, 1 = Number, 2 = Bool, 3 = String).
            let mut matched_port = false;
            let mut kind_ok = false;
            for slot in &self.event_slots {
                if slot.alive && slot.owner == id && slot.name == name {
                    matched_port = true;
                    let fits = matches!(
                        (slot.payload_kind, &payload),
                        (0, ScriptEventPayload::None)
                            | (1, ScriptEventPayload::Number(_))
                            | (2, ScriptEventPayload::Bool(_))
                            | (3, ScriptEventPayload::String(_))
                    );
                    if fits {
                        kind_ok = true;
                        break;
                    }
                }
            }
            if matched_port && !kind_ok {
                limit_err.get_or_insert_with(|| {
                    format!(
                        "Scene3D event '{name}' payload does not match its declared Scene3dEventSlot payloadKind"
                    )
                });
                continue;
            }
            let entry_bytes = script_event_bytes(&name, &payload);
            if self.pending_events.len() >= MAX_PENDING_SCENE3D_EVENTS
                || self.pending_event_bytes.saturating_add(entry_bytes)
                    > MAX_SCENE3D_PENDING_EVENT_BYTES
            {
                limit_err.get_or_insert_with(|| {
                    format!(
                        "Scene3D pending event queue limit exceeded ({MAX_PENDING_SCENE3D_EVENTS} events / {MAX_SCENE3D_PENDING_EVENT_BYTES} bytes)"
                    )
                });
                break;
            }
            self.pending_event_bytes = self.pending_event_bytes.saturating_add(entry_bytes);
            self.pending_events.push(ScriptEventReport {
                node,
                object,
                name,
                payload,
            });
        }
        for cmd in drained_audio {
            let cmd_bytes = audio_cmd_bytes(&cmd);
            if self.pending_audio.len() >= MAX_PENDING_SCENE3D_AUDIO
                || self.pending_audio_bytes.saturating_add(cmd_bytes)
                    > MAX_SCENE3D_PENDING_AUDIO_BYTES
            {
                limit_err.get_or_insert_with(|| {
                    format!(
                        "Scene3D pending audio queue limit exceeded ({MAX_PENDING_SCENE3D_AUDIO} commands / {MAX_SCENE3D_PENDING_AUDIO_BYTES} bytes)"
                    )
                });
                break;
            }
            self.pending_audio_bytes = self.pending_audio_bytes.saturating_add(cmd_bytes);
            self.pending_audio.push(cmd);
        }
        if let Some(msg) = limit_err
            && let Some(e) = self.entries.get_mut(id.as_usize())
        {
            e.last_error = Some(ScriptError::Runtime(msg));
        }
    }

    pub fn take_pending_events(&mut self) -> Vec<ScriptEventReport> {
        self.pending_event_bytes = 0;
        std::mem::take(&mut self.pending_events)
    }

    pub fn take_pending_audio(&mut self) -> Vec<Scene3dAudioCommand> {
        self.pending_audio_bytes = 0;
        let teardown_stops = std::mem::take(&mut self.teardown_audio_stops);
        let raw_cmds = std::mem::take(&mut self.pending_audio);
        let mut out = Vec::with_capacity(teardown_stops.len() + raw_cmds.len());
        out.extend(teardown_stops);
        for cmd in raw_cmds {
            if cmd.stop {
                if let Some(paths) = self.published_audio.get_mut(&cmd.owner_id) {
                    if let Some(pos) = paths.iter().position(|p| p == &cmd.path) {
                        paths.remove(pos);
                    }
                    if paths.is_empty() {
                        self.published_audio.remove(&cmd.owner_id);
                    }
                }
                out.push(cmd);
            } else {
                if let Some(paths) = self.published_audio.get_or_default(cmd.owner_id) {
                    if let Some(pos) = paths.iter().position(|p| p == &cmd.path) {
                        if let Some(existing) = paths.remove(pos) {
                            paths.push_back(existing);
                        }
                    } else {
                        if paths.len() >= MAX_PENDING_SCENE3D_AUDIO
                            && let Some(evicted_path) = paths.pop_front()
                        {
                            // Evict the oldest tracked path with an explicit stop before
                            // publishing the new clip so every active clip remains stoppable.
                            out.push(Scene3dAudioCommand {
                                node: cmd.node,
                                owner_id: cmd.owner_id,
                                path: evicted_path,
                                stop: true,
                                volume: 0.0,
                                pitch: 1.0,
                                looping: false,
                            });
                        }
                        paths.push_back(cmd.path.clone());
                    }
                }
                out.push(cmd);
            }
        }
        out
    }

    fn cancel_and_release_entry_captures(&mut self, id: Scene3dId, deliver_cancel: bool) -> bool {
        let mut to_cancel: Vec<(i32, NodeIdx, f32, f32)> = Vec::new();
        if deliver_cancel {
            for (pid, &(cid, node, lx, ly)) in self.captured_pointers.iter() {
                if cid == id {
                    to_cancel.push((pid, node, lx, ly));
                }
            }
            crate::compact_sort::sort_unstable_by_key(&mut to_cancel, |&(pid, ..)| pid);
            for &(pid, ..) in &to_cancel {
                self.captured_pointers.remove(&pid);
            }
        }
        let mut dirtied = false;
        for (pid, node, lx, ly) in to_cancel {
            let res = self.dispatch_pointer_for_node(node, ScriptPointerPhase::Cancel, pid, lx, ly);
            dirtied |= res.dirtied || res.captured.is_some();
        }
        self.release_entry_captures(id);
        dirtied
    }

    /// Release retained GPU offscreen targets and cancel/release active pointer captures
    /// for any dead, sleeping, or collapsed `<scene3d>` node, delivering `pointerCancel`
    /// to surviving controllers before dropping their captures.
    pub fn release_sleeping_targets(&mut self, tree: &TreeTable) -> bool {
        let mut sleeping_ids: Vec<(Scene3dId, bool)> = Vec::new();
        for (i, e) in self.entries.iter_mut().enumerate() {
            if !e.alive {
                continue;
            }
            let node_alive = tree.is_idx_alive(e.node);
            if !node_alive
                || tree.any_in_ancestry_has_flag(
                    e.node,
                    NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0),
                )
            {
                e.release_surface_targets();
                sleeping_ids.push((Scene3dId(i as u32), node_alive));
            }
        }
        let mut dirtied = false;
        for (sid, node_alive) in sleeping_ids {
            dirtied |= self.cancel_and_release_entry_captures(sid, node_alive);
        }
        dirtied
    }

    /// Synchronize each live awake `<scene3d>` entry's effective `last_dt` for the
    /// upcoming frame BEFORE `notify_resize` runs so resize callbacks observe the
    /// current frame delta (e.g. `0.0` when paused or `timeScale == 0`).
    pub fn prepare_frame_dt(&mut self, dt: f32, tree: &TreeTable) {
        for e in &self.entries {
            if !e.alive || !e.initialized || e.init_failed || !tree.is_idx_alive(e.node) {
                continue;
            }
            if tree.any_in_ancestry_has_flag(
                e.node,
                NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0),
            ) {
                continue;
            }
            let rm_pause =
                self.reduced_motion && e.reduce_motion_policy == Scene3dReduceMotionPolicy::Pause;
            let effective_dt =
                if e.paused || rm_pause || !dt.is_finite() || dt <= 0.0 || e.time_scale <= 0.0 {
                    0.0
                } else {
                    (dt * e.time_scale).min(0.25)
                };
            e.world.borrow_mut().last_dt = effective_dt;
        }
    }

    /// Notify a `<scene3d>` entry of its solved logical layout box size.
    /// Returns `true` if the size changed.
    pub fn notify_resize(&mut self, id: Scene3dId, width: f32, height: f32) -> bool {
        let Some(e) = self.entries.get_mut(id.as_usize()).filter(|e| e.alive) else {
            return false;
        };
        if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
            return false;
        }
        let changed = {
            let mut w = e.world.borrow_mut();
            let c = (w.width - width).abs() > 0.25 || (w.height - height).abs() > 0.25;
            if c {
                w.width = width;
                w.height = height;
                w.dirty_render = true;
            }
            c
        };
        let mut failed_resize = false;
        if changed && e.initialized && !e.init_failed {
            e.pixel_ratio_dirty = false;
            #[cfg(feature = "scripting-luau")]
            if let Some(vm) = e.vm_state.as_mut() {
                match vm.call_resize(width, height, &e.world) {
                    Ok(()) => {
                        if vm.has_advance() {
                            e.advance_wants_time = true;
                            e.needs_settle_advance = true;
                        }
                    }
                    Err(err) => {
                        e.last_error = Some(err);
                        e.init_failed = true;
                        e.advance_wants_time = false;
                        e.needs_settle_advance = false;
                        failed_resize = true;
                    }
                }
            }
            if failed_resize {
                self.finish_entry_failure(id);
            } else {
                self.collect_entry_queues(id);
            }
        }
        changed
    }

    #[inline]
    pub fn is_captured_pointer(&self, pointer_id: i32) -> bool {
        self.captured_pointers.contains_key(&pointer_id)
    }

    /// Record that `pointer_id` began an active press gesture.
    pub fn note_pointer_down(&mut self, pointer_id: i32) {
        self.active_pointers.insert(pointer_id);
    }

    /// Clear tracked pointer capture and position history for a completed pointer gesture across all scenes.
    pub fn clear_pointer_history(&mut self, pointer_id: i32) {
        self.captured_pointers.remove(&pointer_id);
        self.active_pointers.remove(&pointer_id);
        self.last_pointer_positions
            .retain(|(pid, _), _| pid != pointer_id);
    }

    pub fn dispatch_pointer_for_node(
        &mut self,
        node: NodeIdx,
        phase: ScriptPointerPhase,
        pointer_id: i32,
        local_x: f32,
        local_y: f32,
    ) -> ScriptPointerDispatch {
        let Some(id) = self.node_to_entry.get(&node) else {
            return ScriptPointerDispatch::default();
        };
        if phase == ScriptPointerPhase::Down {
            self.active_pointers.insert(pointer_id);
        }
        let (dx, dy) = match phase {
            ScriptPointerPhase::Down => (0.0, 0.0),
            ScriptPointerPhase::Move | ScriptPointerPhase::Up | ScriptPointerPhase::Cancel => {
                match self.last_pointer_positions.get(&(pointer_id, id)) {
                    Some(&(px, py)) => (local_x - px, local_y - py),
                    None => (0.0, 0.0),
                }
            }
        };
        let (invoked, consumed, failed_cb) = {
            let Some(e) = self.entries.get_mut(id.as_usize()).filter(|e| e.alive) else {
                if matches!(phase, ScriptPointerPhase::Up | ScriptPointerPhase::Cancel) {
                    self.captured_pointers.remove(&pointer_id);
                    self.active_pointers.remove(&pointer_id);
                    self.last_pointer_positions.remove(&(pointer_id, id));
                }
                return ScriptPointerDispatch::default();
            };
            if !e.initialized || e.init_failed {
                if matches!(phase, ScriptPointerPhase::Up | ScriptPointerPhase::Cancel) {
                    self.captured_pointers.remove(&pointer_id);
                    self.active_pointers.remove(&pointer_id);
                    self.last_pointer_positions.remove(&(pointer_id, id));
                }
                return ScriptPointerDispatch::default();
            }
            #[cfg(feature = "scripting-luau")]
            let (inv, c, failed) = if let Some(vm) = e.vm_state.as_mut() {
                match vm.call_pointer(phase, pointer_id, local_x, local_y, dx, dy, &e.world) {
                    Ok((inv, c)) => {
                        if inv && vm.has_advance() {
                            e.advance_wants_time = true;
                            e.needs_settle_advance = true;
                        }
                        (inv, c, false)
                    }
                    Err(err) => {
                        e.last_error = Some(err);
                        e.init_failed = true;
                        e.advance_wants_time = false;
                        e.needs_settle_advance = false;
                        (true, false, true)
                    }
                }
            } else {
                (false, false, false)
            };
            #[cfg(not(feature = "scripting-luau"))]
            let (inv, c, failed) = {
                let _ = (phase, pointer_id, local_x, local_y, dx, dy);
                (false, false, false)
            };
            if inv {
                e.world.borrow_mut().dirty_render = true;
            }
            (inv, c, failed)
        };
        if failed_cb {
            self.finish_entry_failure(id);
            return ScriptPointerDispatch {
                captured: None,
                dirtied: true,
            };
        }
        if invoked {
            self.collect_entry_queues(id);
        }
        match phase {
            ScriptPointerPhase::Down | ScriptPointerPhase::Move => {
                self.last_pointer_positions
                    .insert((pointer_id, id), (local_x, local_y));
            }
            ScriptPointerPhase::Up | ScriptPointerPhase::Cancel => {
                self.last_pointer_positions.remove(&(pointer_id, id));
            }
        }
        let captured = match phase {
            ScriptPointerPhase::Down => {
                if consumed {
                    self.captured_pointers
                        .insert(pointer_id, (id, node, local_x, local_y));
                    Some(node)
                } else {
                    None
                }
            }
            ScriptPointerPhase::Move => {
                if let Some((cid, cap_node, px, py)) = self.captured_pointers.get_mut(&pointer_id)
                    && *cid == id
                {
                    *px = local_x;
                    *py = local_y;
                    Some(*cap_node)
                } else if consumed {
                    if self.active_pointers.contains(&pointer_id) {
                        self.captured_pointers
                            .insert(pointer_id, (id, node, local_x, local_y));
                    }
                    Some(node)
                } else {
                    None
                }
            }
            ScriptPointerPhase::Up | ScriptPointerPhase::Cancel => {
                if self
                    .captured_pointers
                    .get(&pointer_id)
                    .is_some_and(|&(cid, ..)| cid == id)
                {
                    self.captured_pointers.remove(&pointer_id);
                    Some(node)
                } else if consumed {
                    Some(node)
                } else {
                    None
                }
            }
        };
        ScriptPointerDispatch {
            captured,
            dirtied: invoked || captured.is_some(),
        }
    }

    pub fn dispatch_captured_pointer(
        &mut self,
        phase: ScriptPointerPhase,
        pointer_id: i32,
        screen_x: f32,
        screen_y: f32,
        world_fn: impl FnOnce(NodeIdx) -> Mat2D,
    ) -> ScriptPointerDispatch {
        let Some(&(_id, node, _, _)) = self.captured_pointers.get(&pointer_id) else {
            return ScriptPointerDispatch::default();
        };
        let world = world_fn(node);
        let mut inv = Mat2D::default();
        let local = if world.invert(&mut inv) {
            inv * Vec2D::new(screen_x, screen_y)
        } else {
            Vec2D::new(screen_x, screen_y)
        };
        self.dispatch_pointer_for_node(node, phase, pointer_id, local.x, local.y)
    }

    /// Dispatch a wheel event to `node`. Returns `(consumed, dirtied)`.
    pub fn dispatch_wheel_for_node(
        &mut self,
        node: NodeIdx,
        local_x: f32,
        local_y: f32,
        dx: f32,
        dy: f32,
    ) -> (bool, bool) {
        let Some(id) = self.node_to_entry.get(&node) else {
            return (false, false);
        };
        let (invoked, handled, failed_cb) = {
            let Some(e) = self.entries.get_mut(id.as_usize()).filter(|e| e.alive) else {
                return (false, false);
            };
            if !e.initialized || e.init_failed {
                return (false, false);
            }
            #[cfg(feature = "scripting-luau")]
            let (inv, h, failed) = if let Some(vm) = e.vm_state.as_mut() {
                match vm.call_wheel(local_x, local_y, dx, dy, &e.world) {
                    Ok((inv, h)) => {
                        if inv && vm.has_advance() {
                            e.advance_wants_time = true;
                            e.needs_settle_advance = true;
                        }
                        (inv, h, false)
                    }
                    Err(err) => {
                        e.last_error = Some(err);
                        e.init_failed = true;
                        e.advance_wants_time = false;
                        e.needs_settle_advance = false;
                        (true, false, true)
                    }
                }
            } else {
                (false, false, false)
            };
            #[cfg(not(feature = "scripting-luau"))]
            let (inv, h, failed) = {
                let _ = (local_x, local_y, dx, dy);
                (false, false, false)
            };
            if inv {
                e.world.borrow_mut().dirty_render = true;
            }
            (inv, h, failed)
        };
        if failed_cb {
            self.finish_entry_failure(id);
        } else if invoked {
            self.collect_entry_queues(id);
        }
        (handled, invoked)
    }

    /// Advance all live awake `<scene3d>` nodes with zero idle cost when static.
    pub fn advance(&mut self, dt: f32, tree: &TreeTable) -> Scene3dAdvanceStats {
        self.advance_inner(dt, tree, Scene3dAdvanceMode::Frame)
    }

    /// Returns `true` when any live, awake, unpaused `<scene3d>` entry with an
    /// `advance` handler has un-settled mutations (`needs_settle_advance == true`).
    pub fn has_dirty_settle_advance(&self, tree: &TreeTable) -> bool {
        self.entries.iter().any(|e| {
            if !e.alive
                || !e.initialized
                || e.init_failed
                || !e.needs_settle_advance
                || !Self::entry_is_awake(e.node, tree)
            {
                return false;
            }
            let rm_pause = self.reduced_motion
                && e.reduce_motion_policy == Scene3dReduceMotionPolicy::Pause;
            if e.paused || rm_pause {
                return false;
            }
            #[cfg(feature = "scripting-luau")]
            {
                e.vm_state
                    .as_ref()
                    .is_some_and(luau_bindings::Scene3dVmState::has_advance)
            }
            #[cfg(not(feature = "scripting-luau"))]
            {
                false
            }
        })
    }

    /// Advance (or settle, according to `mode`) all live awake `<scene3d>` nodes.
    pub(crate) fn advance_inner(
        &mut self,
        dt: f32,
        tree: &TreeTable,
        mode: Scene3dAdvanceMode,
    ) -> Scene3dAdvanceStats {
        if self.node_to_entry.is_empty() {
            return Scene3dAdvanceStats::default();
        }
        let mut stats = Scene3dAdvanceStats::default();
        let len = self.entries.len();
        for i in 0..len {
            let id = Scene3dId(i as u32);
            let (
                alive,
                node,
                initialized,
                init_failed,
                paused,
                time_scale,
                rm_pause,
                inputs_dirty,
                pixel_ratio_dirty,
            ) = {
                let e = &self.entries[i];
                (
                    e.alive,
                    e.node,
                    e.initialized,
                    e.init_failed,
                    e.paused,
                    e.time_scale,
                    self.reduced_motion
                        && e.reduce_motion_policy == Scene3dReduceMotionPolicy::Pause,
                    e.inputs_dirty,
                    e.pixel_ratio_dirty,
                )
            };
            if !alive || !tree.is_idx_alive(node) {
                continue;
            }
            if tree.any_in_ancestry_has_flag(
                node,
                NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0),
            ) {
                self.entries[i].release_surface_targets();
                self.cancel_and_release_entry_captures(id, true);
                continue;
            }
            if !initialized || init_failed {
                continue;
            }

            #[cfg(feature = "scripting-luau")]
            if let Some(vm) = self.entries[i].vm_state.as_mut() {
                vm.poll_audio();
            }

            // Compute and store `last_dt` BEFORE invoking reactive callbacks or
            // returning on paused/zero-dt steps so `scene.dt` and material uniforms
            // never observe a stale nonzero delta from an earlier step.
            let effective_dt =
                if paused || rm_pause || !dt.is_finite() || dt <= 0.0 || time_scale <= 0.0 {
                    0.0
                } else {
                    (dt * time_scale).min(0.25)
                };
            if mode == Scene3dAdvanceMode::Frame {
                self.entries[i].world.borrow_mut().last_dt = effective_dt;
            }

            // 0. Pending display-scale (`pixelRatio`) resize notification queued by host/renderer.
            let mut updated_this_tick = false;
            let mut failed_this_tick = false;
            if pixel_ratio_dirty {
                #[cfg(feature = "scripting-luau")]
                {
                    let (w_cur, h_cur) = {
                        let w = self.entries[i].world.borrow();
                        (w.width, w.height)
                    };
                    let e = &mut self.entries[i];
                    e.pixel_ratio_dirty = false;
                    if let Some(vm) = e.vm_state.as_mut() {
                        if vm.has_resize() {
                            updated_this_tick = true;
                        }
                        match vm.call_resize(w_cur, h_cur, &e.world) {
                            Ok(()) => {
                                if vm.has_advance() {
                                    e.advance_wants_time = true;
                                    e.needs_settle_advance = true;
                                }
                            }
                            Err(err) => {
                                e.last_error = Some(err);
                                e.init_failed = true;
                                e.advance_wants_time = false;
                                e.needs_settle_advance = false;
                                failed_this_tick = true;
                            }
                        }
                    }
                }
                #[cfg(not(feature = "scripting-luau"))]
                {
                    self.entries[i].pixel_ratio_dirty = false;
                }
                if !failed_this_tick {
                    self.collect_entry_queues(id);
                }
            }
            if failed_this_tick {
                self.finish_entry_failure(id);
                self.entries[i].world.borrow_mut().update_world_transforms();
                continue;
            }

            // 1. Reactive `update(self)` runs ONLY when a bound Primer Input changed.
            if inputs_dirty {
                #[cfg(feature = "scripting-luau")]
                {
                    let e = &mut self.entries[i];
                    e.inputs_dirty = false;
                    if let Some(vm) = e.vm_state.as_mut() {
                        updated_this_tick = true;
                        if let Err(err) = vm.call_update(&e.world) {
                            e.last_error = Some(err);
                            e.init_failed = true;
                            e.advance_wants_time = false;
                            e.needs_settle_advance = false;
                            e.pending_triggers.clear();
                            failed_this_tick = true;
                        }
                    }
                }
                if !failed_this_tick {
                    self.collect_entry_queues(id);
                }
            }
            if failed_this_tick {
                self.finish_entry_failure(id);
                self.entries[i].world.borrow_mut().update_world_transforms();
                continue;
            }

            // 1b. Drain triggers deferred while this scene was sleeping/collapsed.
            let pending_trigs = std::mem::take(&mut self.entries[i].pending_triggers);
            if !pending_trigs.is_empty() {
                for trig_name in pending_trigs {
                    #[cfg(feature = "scripting-luau")]
                    {
                        let e = &mut self.entries[i];
                        if let Some(vm) = e.vm_state.as_mut() {
                            updated_this_tick = true;
                            match vm.call_trigger(&trig_name, &e.world) {
                                Ok(()) => {
                                    if vm.has_advance() {
                                        e.advance_wants_time = true;
                                        e.needs_settle_advance = true;
                                    }
                                }
                                Err(err) => {
                                    e.last_error = Some(err);
                                    e.init_failed = true;
                                    e.advance_wants_time = false;
                                    e.needs_settle_advance = false;
                                    failed_this_tick = true;
                                }
                            }
                            e.world.borrow_mut().dirty_render = true;
                        }
                    }
                    #[cfg(not(feature = "scripting-luau"))]
                    {
                        let _ = trig_name;
                    }
                    if failed_this_tick {
                        break;
                    }
                    self.collect_entry_queues(id);
                }
            }
            if failed_this_tick {
                self.finish_entry_failure(id);
                self.entries[i].world.borrow_mut().update_world_transforms();
                continue;
            }

            // 2. Per-frame `advance(self, dt)` & clip clocks (Frame), dirty-only
            //    `advance(self, 0.0)` reconciliation (SettleDirty), or reactive-only
            //    skip (ReactiveOnly).
            let mut wants_time = false;
            let mut ticked_scene = updated_this_tick;
            match mode {
                Scene3dAdvanceMode::ReactiveOnly => {
                    wants_time = self.effective_owes_time(id, tree);
                }
                Scene3dAdvanceMode::SettleDirty => {
                    if !paused
                        && !rm_pause
                        && self.entries.get(i).is_some_and(|e| e.needs_settle_advance)
                    {
                        if let Some(e) = self.entries.get_mut(i) {
                            e.needs_settle_advance = false;
                            #[cfg(feature = "scripting-luau")]
                            if let Some(vm) = e.vm_state.as_mut()
                                && vm.has_advance()
                            {
                                let prev_last_dt = {
                                    let mut w = e.world.borrow_mut();
                                    let prev = w.last_dt;
                                    w.last_dt = 0.0;
                                    prev
                                };
                                let call_res = vm.call_advance(0.0, &e.world);
                                e.world.borrow_mut().last_dt = prev_last_dt;
                                match call_res {
                                    Ok(keep_running) => {
                                        e.advance_wants_time = keep_running;
                                        e.world.borrow_mut().dirty_render = true;
                                    }
                                    Err(err) => {
                                        e.last_error = Some(err);
                                        e.init_failed = true;
                                        e.advance_wants_time = false;
                                        e.needs_settle_advance = false;
                                        failed_this_tick = true;
                                    }
                                }
                                ticked_scene = true;
                            }
                        }
                        if failed_this_tick {
                            self.finish_entry_failure(id);
                        } else {
                            self.collect_entry_queues(id);
                        }
                    }
                    if !failed_this_tick {
                        wants_time = self.effective_owes_time(id, tree);
                    }
                }
                Scene3dAdvanceMode::Frame if !paused && !rm_pause => {
                    let world_rc = Rc::clone(&self.entries[i].world);
                    if effective_dt > 0.0 {
                        let mut w = world_rc.borrow_mut();
                        w.elapsed_time += effective_dt;
                        if w.advance_clips(effective_dt) {
                            ticked_scene = true;
                        }
                    }

                    #[cfg(feature = "scripting-luau")]
                    {
                        let e = &mut self.entries[i];
                        let should_advance = e.advance_wants_time || e.needs_settle_advance;
                        if should_advance {
                            e.needs_settle_advance = false;
                            if let Some(vm) = e.vm_state.as_mut()
                                && vm.has_advance()
                            {
                                match vm.call_advance(effective_dt, &e.world) {
                                    Ok(keep_running) => {
                                        e.advance_wants_time = keep_running;
                                        wants_time |= keep_running;
                                        if keep_running {
                                            e.world.borrow_mut().dirty_render = true;
                                        }
                                    }
                                    Err(err) => {
                                        e.last_error = Some(err);
                                        e.init_failed = true;
                                        e.advance_wants_time = false;
                                        e.needs_settle_advance = false;
                                        wants_time = false;
                                        failed_this_tick = true;
                                    }
                                }
                                ticked_scene = true;
                            }
                        }
                    }
                    #[cfg(not(feature = "scripting-luau"))]
                    {
                        self.entries[i].needs_settle_advance = false;
                    }
                    if failed_this_tick {
                        self.finish_entry_failure(id);
                    } else {
                        self.collect_entry_queues(id);
                    }

                    if !failed_this_tick && time_scale > 0.0 {
                        let w = self.entries[i].world.borrow();
                        let surface_gpu = self.entries[i]
                            .surface
                            .last_sample_count()
                            .map(|s| (&self.gpu, s));
                        if w.has_playing_clips()
                            || w.has_time_dependent_material_with_gpu(surface_gpu)
                        {
                            wants_time = true;
                            drop(w);
                            self.entries[i].world.borrow_mut().dirty_render = true;
                        }
                    }
                }
                Scene3dAdvanceMode::Frame => {}
            }

            if ticked_scene {
                stats.scenes_advanced += 1;
            }
            self.entries[i].world.borrow_mut().update_world_transforms();
            stats.owes_time |= wants_time;
        }
        stats
    }

    /// Returns whether the specific `<scene3d>` entry currently requires another
    /// animation frame (accounting for pause, sleep/collapse, reduced-motion policy,
    /// time scale, Luau `advance` return state, playing glTF clips, and time-dependent
    /// materials).
    pub fn effective_owes_time(&self, id: Scene3dId, tree: &TreeTable) -> bool {
        let Some(e) = self.entries.get(id.as_usize()).filter(|e| e.alive) else {
            return false;
        };
        if !e.initialized || e.init_failed || !tree.is_idx_alive(e.node) {
            return false;
        }
        if tree.any_in_ancestry_has_flag(
            e.node,
            NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0),
        ) {
            return false;
        }
        if e.inputs_dirty || e.pixel_ratio_dirty || !e.pending_triggers.is_empty() {
            return true;
        }
        let rm_pause =
            self.reduced_motion && e.reduce_motion_policy == Scene3dReduceMotionPolicy::Pause;
        if e.paused || rm_pause {
            return false;
        }
        #[cfg(feature = "scripting-luau")]
        let script_wants = (e.advance_wants_time || e.needs_settle_advance)
            && e.vm_state
                .as_ref()
                .is_some_and(luau_bindings::Scene3dVmState::has_advance);
        #[cfg(not(feature = "scripting-luau"))]
        let script_wants = false;
        if script_wants {
            return true;
        }
        if e.time_scale > 0.0 {
            let w = e.world.borrow();
            let surface_gpu = e.surface.last_sample_count().map(|s| (&self.gpu, s));
            return w.has_playing_clips()
                || w.has_time_dependent_material_with_gpu(surface_gpu);
        }
        false
    }

    /// Returns whether any live awake `<scene3d>` currently owes another frame.
    pub fn any_owes_time(&self, tree: &TreeTable) -> bool {
        (0..self.entries.len()).any(|i| self.effective_owes_time(Scene3dId(i as u32), tree))
    }

    /// Predicts `(pixel_w, pixel_h, provably_opaque)` for direct `backdrop-filter`
    /// sampling over `<scene3d>`.
    ///
    /// A `<scene3d>` is provably opaque ONLY when its clear color has `alpha >= 1.0`
    /// and it has no alive custom `Material3d` shaders (the built-in PBR shader writes
    /// `alpha = 1.0` on opaque draws, and `AlphaBlend`/`Additive` blend states preserve
    /// `dst_alpha = 1.0`).
    pub(crate) fn predict_direct_backdrop_info(
        &self,
        id: Scene3dId,
        width: f32,
        height: f32,
    ) -> Option<(u32, u32, bool)> {
        if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
            return None;
        }
        let e = self
            .entries
            .get(id.as_usize())
            .filter(|e| e.alive && e.initialized)?;
        let res_scale = e.resolution_scale.clamp(0.25, 2.0);
        let w = e.world.borrow();
        let display_scale = w.pixel_ratio.clamp(0.5, 4.0);
        let pixel_w = ((width * res_scale * display_scale).round() as u32)
            .clamp(1, MAX_SCENE3D_TARGET_DIMENSION);
        let pixel_h = ((height * res_scale * display_scale).round() as u32)
            .clamp(1, MAX_SCENE3D_TARGET_DIMENSION);
        let provably_opaque = w
            .background
            .is_some_and(|bg| bg[3].is_finite() && bg[3] >= 1.0 - (0.5 / 255.0))
            && !w
                .materials
                .iter()
                .any(|m| m.alive && m.shader_asset_id != u32::MAX);
        Some((pixel_w, pixel_h, provably_opaque))
    }

    /// Render one `<scene3d>` entry into its offscreen ORE target and composite
    /// into `renderer` scaled to `(width, height)`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_scene3d(
        &mut self,
        id: Scene3dId,
        world_xform: Mat2D,
        width: f32,
        height: f32,
        opacity: f32,
        models: &Model3dTable,
        shaders: &ShaderTable,
        videos: &VideoTable,
        renderer: &mut dyn Renderer,
        factory: &mut dyn Factory,
    ) -> bool {
        self.draw_scene3d_returning_output(
            id,
            world_xform,
            width,
            height,
            opacity,
            models,
            shaders,
            videos,
            renderer,
            factory,
        )
        .is_some()
    }

    pub(crate) fn composite_scene3d_canvas(
        rendered: &crate::shader::RenderedOreCanvas,
        world_xform: Mat2D,
        width: f32,
        height: f32,
        opacity: f32,
        renderer: &mut dyn Renderer,
    ) {
        let pixel_w = rendered.active_width.max(1);
        let pixel_h = rendered.active_height.max(1);
        let sx = width / pixel_w as f32;
        let sy = height / pixel_h as f32;
        #[allow(clippy::arithmetic_side_effects)]
        let xform = world_xform * Mat2D::from_scale(sx, sy);
        renderer.save();
        renderer.transform(RenderMat2D(*xform.values()));
        let img = rendered.canvas.borrow().render_image();
        renderer.draw_image(
            Some(img.as_ref()),
            ImageSampler::LINEAR_CLAMP,
            BlendMode::SrcOver,
            opacity.clamp(0.0, 1.0),
        );
        renderer.restore();
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_scene3d_returning_output(
        &mut self,
        id: Scene3dId,
        world_xform: Mat2D,
        width: f32,
        height: f32,
        opacity: f32,
        models: &Model3dTable,
        shaders: &ShaderTable,
        videos: &VideoTable,
        renderer: &mut dyn Renderer,
        factory: &mut dyn Factory,
    ) -> Option<crate::shader::RenderedOreCanvas> {
        let rendered =
            self.render_scene3d_to_canvas(id, width, height, models, shaders, videos, factory)?;
        Self::composite_scene3d_canvas(&rendered, world_xform, width, height, opacity, renderer);
        Some(rendered)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_scene3d_to_canvas(
        &mut self,
        id: Scene3dId,
        width: f32,
        height: f32,
        models: &Model3dTable,
        shaders: &ShaderTable,
        videos: &VideoTable,
        factory: &mut dyn Factory,
    ) -> Option<crate::shader::RenderedOreCanvas> {
        let _ = (models, shaders);
        if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
            return None;
        }
        // Drain any destroyed procedural meshes and cached instance batches from the surface GPU cache.
        if let Some(e_mut) = self.entries.get_mut(id.as_usize()).filter(|e| e.alive) {
            let (evicted_meshes, evicted_batches) = {
                let mut w = e_mut.world.borrow_mut();
                (
                    std::mem::take(&mut w.evicted_gpu_mesh_ids),
                    std::mem::take(&mut w.evicted_gpu_batch_ids),
                )
            };
            for gid in evicted_meshes {
                e_mut.surface.invalidate_procedural_mesh(gid);
            }
            for bid in evicted_batches {
                e_mut.surface.invalidate_instance_batch(bid);
            }
        }
        let e = self
            .entries
            .get(id.as_usize())
            .filter(|e| e.alive && e.initialized)?;
        let res_scale = e.resolution_scale.clamp(0.25, 2.0);
        let display_scale = e.world.borrow().pixel_ratio.clamp(0.5, 4.0);
        let pixel_w = ((width * res_scale * display_scale).round() as u32)
            .clamp(1, MAX_SCENE3D_TARGET_DIMENSION);
        let pixel_h = ((height * res_scale * display_scale).round() as u32)
            .clamp(1, MAX_SCENE3D_TARGET_DIMENSION);

        // Reuse cached offscreen frame when clean, dimensions match, AND no
        // rendered video texture delivered a new decoded frame (checked by both
        // image identity and monotonic frame revision for recycled texture rings)!
        let memoryless_targets = self.gpu.supports_memoryless_targets(factory);
        let msaa_capabilities_changed = e
            .surface
            .last_confirmed_max_samples()
            .is_some_and(|prev| prev != self.gpu.confirmed_max_samples(factory))
            || e.surface
                .last_memoryless_targets()
                .is_some_and(|prev| prev != memoryless_targets);
        {
            let w = e.world.borrow();
            let video_frame_changed =
                e.last_video_frames
                    .iter()
                    .any(|(vid, &(last_id, last_rev))| {
                        let cur_id = videos
                            .render_image_for_video(vid)
                            .map(|img| img.image_identity());
                        let cur_rev = videos.frame_revision(vid);
                        cur_id != last_id || cur_rev != last_rev
                    });
            let material_failures_changed = !w.materials.is_empty()
                && e.last_custom_material_failure_generation
                    != self.gpu.custom_material_failure_generation();
            if !w.dirty_render
                && !video_frame_changed
                && !msaa_capabilities_changed
                && !material_failures_changed
                && let Some(canvas) = e.surface.current_canvas()
            {
                let img = canvas.borrow().render_image();
                if img.width() == pixel_w && img.height() == pixel_h {
                    return Some(crate::shader::RenderedOreCanvas {
                        canvas: canvas.clone(),
                        active_width: pixel_w,
                        active_height: pixel_h,
                    });
                }
            }
        }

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
        let world_rc = Rc::clone(&self.entries[id.as_usize()].world);
        world_rc.borrow_mut().update_world_transforms();

        // Compute an upper bound on this frame's required non-target GPU memory
        // (procedural meshes, base/sorted/contact-shadow instance streams, skinned &
        // morphed glTF vertex streams, and per-draw UBOs) so 4x MSAA falls back to 1x
        // BEFORE sacrificing animated deformations, contact shadows, or draw slots.
        let contact_shadow_quad_bytes_est = (self.contact_shadow_quad_vb.len() as u64)
            .saturating_add(self.contact_shadow_quad_ib.len() as u64);
        let (procedural_mesh_bytes, active_instance_bytes, sample_count) = {
            let reg = self.registry.borrow();
            let w = world_rc.borrow();
            let use_contact = w.shadow_mode == Scene3dShadowMode::Contact;
            let use_dir = w.shadow_mode == Scene3dShadowMode::Directional;
            let msaa_target_bytes = estimate_scene3d_resident_target_bytes(
                pixel_w,
                pixel_h,
                use_dir,
                4,
                memoryless_targets,
            );
            let mut msaa_feasible = self.gpu.select_sample_count(
                factory,
                pixel_w,
                pixel_h,
                use_dir,
                0,
            ) >= 4;
            let msaa_non_target_budget =
                MAX_SCENE3D_AGGREGATE_GPU_BYTES.saturating_sub(msaa_target_bytes);

            let mut proc_mesh_seen = vec![false; w.meshes.len()];
            let mut procedural_mesh_bytes: u64 = 0;
            let mut estimated_deform_bytes: u64 = 0;
            let mut estimated_draws: u64 = 0;
            let mut draw_budget_left: usize = MAX_SCENE3D_DRAWS_PER_FRAME;
            for i in 0..w.alive.len() {
                if !w.alive[i] || !w.visible[i] {
                    continue;
                }
                match w.source[i] {
                    EntityGeometrySource::Empty => {}
                    EntityGeometrySource::Mesh(mh) => {
                        if w.mesh_alive(mh) {
                            let slot = mh.slot as usize;
                            if !proc_mesh_seen[slot] {
                                proc_mesh_seen[slot] = true;
                                let m = &w.meshes[slot];
                                procedural_mesh_bytes = procedural_mesh_bytes
                                    .saturating_add(m.vertex_bytes.len() as u64)
                                    .saturating_add(m.index_bytes.len() as u64);
                            }
                            if msaa_feasible && draw_budget_left > 0 {
                                let d = if use_contact && w.cast_shadow[i] { 2 } else { 1 };
                                let take = d.min(draw_budget_left);
                                draw_budget_left -= take;
                                estimated_draws = estimated_draws.saturating_add(take as u64);
                            }
                        }
                    }
                    EntityGeometrySource::Model { asset_id, .. } => {
                        if msaa_feasible
                            && draw_budget_left > 0
                            && let Some(asset) = reg.models_by_id.get(&asset_id)
                        {
                            let prim_draws = asset.baked.draws.len().min(draw_budget_left);
                            draw_budget_left = draw_budget_left.saturating_sub(prim_draws);
                            let cs_draw = usize::from(
                                use_contact
                                    && w.cast_shadow[i]
                                    && prim_draws > 0
                                    && draw_budget_left > 0,
                            );
                            draw_budget_left = draw_budget_left.saturating_sub(cs_draw);
                            estimated_draws =
                                estimated_draws.saturating_add((prim_draws + cs_draw) as u64);
                            if w.anim_state[i].is_some() {
                                for draw in asset.baked.draws.iter().take(prim_draws) {
                                    let Some(bm) = asset.baked.meshes.get(draw.mesh_index) else {
                                        continue;
                                    };
                                    let Some(prim) = asset
                                        .model
                                        .meshes
                                        .get(bm.mesh)
                                        .and_then(|m| m.primitives.get(bm.primitive))
                                    else {
                                        continue;
                                    };
                                    if draw.skin.is_some() || !prim.morph_targets.is_empty() {
                                        let vcount =
                                            bm.vertices.len().max(prim.positions.len()).min(MAX_BAKED_VERTICES) as u64;
                                        estimated_deform_bytes = estimated_deform_bytes
                                            .saturating_add(vcount.saturating_mul(
                                                PbrVertex::STRIDE_BYTES as u64,
                                            ));
                                        if procedural_mesh_bytes
                                            .saturating_add(estimated_deform_bytes)
                                            > msaa_non_target_budget
                                        {
                                            msaa_feasible = false;
                                            break;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            let mut active_instance_bytes: u64 = 0;
            let mut extra_batch_instance_bytes: u64 = 0;
            for b in &w.batches {
                if !b.alive || !b.visible || b.active_count == 0 {
                    continue;
                }
                let b_inst_bytes =
                    (b.active_count as u64).saturating_mul(u64::from(SCENE3D_INSTANCE_STRIDE));
                active_instance_bytes = active_instance_bytes.saturating_add(b_inst_bytes);
                let mut batch_draw_cnt: u64 = 0;
                let mut transparent_prim_cnt: u64 = 0;
                match b.source {
                    EntityGeometrySource::Empty => {}
                    EntityGeometrySource::Mesh(mh) => {
                        if w.mesh_alive(mh) {
                            let slot = mh.slot as usize;
                            if !proc_mesh_seen[slot] {
                                proc_mesh_seen[slot] = true;
                                let m = &w.meshes[slot];
                                procedural_mesh_bytes = procedural_mesh_bytes
                                    .saturating_add(m.vertex_bytes.len() as u64)
                                    .saturating_add(m.index_bytes.len() as u64);
                            }
                            if msaa_feasible && draw_budget_left > 0 {
                                batch_draw_cnt = 1;
                                let mat_may_be_transparent = b
                                    .material
                                    .filter(|&m| w.material_renderable(m))
                                    .is_some_and(|m| {
                                        resolve_material_flags(
                                            &w,
                                            Some(m.slot as usize),
                                            0,
                                            false,
                                            0.5,
                                        )
                                        .0 >= 2
                                    });
                                transparent_prim_cnt = u64::from(mat_may_be_transparent);
                            }
                        }
                    }
                    EntityGeometrySource::Model { asset_id, .. } => {
                        if msaa_feasible
                            && draw_budget_left > 0
                            && let Some(asset) = reg.models_by_id.get(&asset_id)
                        {
                            let capped_prims = asset.baked.draws.len().min(draw_budget_left);
                            batch_draw_cnt = capped_prims as u64;
                            let mat_may_be_transparent = b
                                .material
                                .filter(|&m| w.material_renderable(m))
                                .is_some_and(|m| {
                                    resolve_material_flags(
                                        &w,
                                        Some(m.slot as usize),
                                        0,
                                        false,
                                        0.5,
                                    )
                                    .0 >= 2
                                });
                            transparent_prim_cnt = if mat_may_be_transparent {
                                batch_draw_cnt
                            } else {
                                asset
                                    .baked
                                    .draws
                                    .iter()
                                    .take(capped_prims)
                                    .filter(|d| d.alpha_mode >= 2)
                                    .count() as u64
                            };
                        }
                    }
                }
                if msaa_feasible && batch_draw_cnt > 0 {
                    let opaque_prim_cnt = batch_draw_cnt.saturating_sub(transparent_prim_cnt);
                    let extra_streams = transparent_prim_cnt
                        .saturating_add(u64::from(opaque_prim_cnt > 0))
                        .saturating_add(u64::from(use_contact && b.cast_shadow));
                    extra_batch_instance_bytes = extra_batch_instance_bytes
                        .saturating_add(extra_streams.saturating_mul(b_inst_bytes));
                    // Decrement `draw_budget_left` by the *minimum* draws this batch
                    // consumes (`batch_draw_cnt`) so a high-instance batch that collapses
                    // into 1 draw cannot hide subsequent batches' sorted instance streams,
                    // while `estimated_draws` tracks the worst-case subdraw UBO count.
                    let min_batch_draws = batch_draw_cnt.min(draw_budget_left as u64) as usize;
                    draw_budget_left = draw_budget_left.saturating_sub(min_batch_draws);
                    let worst_subdraws = transparent_prim_cnt
                        .saturating_mul(b.active_count as u64)
                        .saturating_add(opaque_prim_cnt.saturating_mul(2))
                        .saturating_add(u64::from(use_contact && b.cast_shadow));
                    estimated_draws = estimated_draws
                        .saturating_add(worst_subdraws)
                        .min(MAX_SCENE3D_DRAWS_PER_FRAME as u64);
                    if procedural_mesh_bytes
                        .saturating_add(active_instance_bytes)
                        .saturating_add(extra_batch_instance_bytes)
                        .saturating_add(estimated_deform_bytes)
                        > msaa_non_target_budget
                    {
                        msaa_feasible = false;
                    }
                }
            }
            let sample_count = if msaa_feasible {
                let max_mat_ubo: u64 = w
                    .materials
                    .iter()
                    .filter(|m| m.alive)
                    .map(|m| m.ubo_bytes.len() as u64)
                    .max()
                    .unwrap_or(0);
                let per_draw_ubo_upper = (SCENE3D_UBO_BYTE_SIZE as u64)
                    .saturating_add(if use_dir {
                        SCENE3D_SHADOW_UBO_BYTE_SIZE as u64
                    } else {
                        0
                    })
                    .saturating_add(max_mat_ubo);
                let estimated_ubo_bytes = estimated_draws
                    .min(MAX_SCENE3D_DRAWS_PER_FRAME as u64)
                    .saturating_mul(per_draw_ubo_upper);
                let estimated_contact_quad = if use_contact {
                    contact_shadow_quad_bytes_est
                } else {
                    0
                };
                let reserved_bytes = procedural_mesh_bytes
                    .saturating_add(active_instance_bytes)
                    .saturating_add(extra_batch_instance_bytes)
                    .saturating_add(estimated_deform_bytes)
                    .saturating_add(estimated_ubo_bytes)
                    .saturating_add(estimated_contact_quad);
                self.gpu.select_sample_count(
                    factory,
                    pixel_w,
                    pixel_h,
                    use_dir,
                    reserved_bytes,
                )
            } else {
                1
            };
            (procedural_mesh_bytes, active_instance_bytes, sample_count)
        };

        // Build draw packet snapshot cleanly.
        let reg = self.registry.borrow();
        let w = world_rc.borrow();
        let aspect = (width / height).max(1e-4);
        let view = w.camera.view_matrix();
        let view_proj = w.camera.view_proj(aspect);
        let camera_pos = w.camera.position;

        // Collect active dynamic lights (max 4) & directional shadow matrix.
        let mut packed_lights = [[0.0f32; 16]; 4];
        let mut light_slot = 0usize;
        let mut shadow_dir: Option<[f32; 3]> = None;
        for l in &w.lights {
            if !l.alive || !l.enabled || l.kind == Light3dKind::Off || light_slot >= 4 {
                continue;
            }
            let dir_n = normalize3_or(l.direction, [0.0, -1.0, 0.0]);
            let cos_outer = l.outer_angle_deg.clamp(1.0, 89.0).to_radians().cos();
            let cos_inner = l
                .inner_angle_deg
                .clamp(0.5, l.outer_angle_deg.max(1.0))
                .to_radians()
                .cos();
            let casts =
                if l.cast_shadow && l.kind == Light3dKind::Directional && shadow_dir.is_none() {
                    shadow_dir = Some(dir_n);
                    1.0
                } else {
                    0.0
                };
            packed_lights[light_slot] = [
                l.position[0],
                l.position[1],
                l.position[2],
                (l.kind as u8) as f32,
                dir_n[0],
                dir_n[1],
                dir_n[2],
                l.range.max(0.1),
                l.color[0],
                l.color[1],
                l.color[2],
                l.intensity.max(0.0),
                cos_outer,
                cos_inner,
                casts,
                0.0,
            ];
            light_slot += 1;
        }
        let use_directional_shadow = w.shadow_mode == Scene3dShadowMode::Directional;
        let use_contact_shadow = w.shadow_mode == Scene3dShadowMode::Contact;
        if use_directional_shadow && shadow_dir.is_none() {
            shadow_dir = Some(normalize3_or([-0.6, -0.85, -0.7], [0.0, -1.0, 0.0]));
        }
        // Placeholder shadow matrix; when directional shadows are enabled we compute
        // the exact shadow frustum from the draws/deformed bounds emitted below and
        // patch `ubo[128..192]` and `shadow_ubo[0..64]` once without rebaking poses.
        let shadow_view_proj = model_math::IDENTITY;

        let (key_color, fill_color, rim_color) = studio_rig_colors(w.environment);
        let clear_color = w.background.unwrap_or([0.0, 0.0, 0.0, 0.0]);
        let ubo_ctx = Scene3dFrameUboCtx {
            view_proj,
            shadow_view_proj,
            camera_pos,
            exposure: w.exposure,
            frame_info: [w.elapsed_time, w.last_dt, width, height],
            tone_mapping: (w.tone_mapping as u8) as f32,
            key_color,
            fill_color,
            rim_color,
            use_directional_shadow,
            packed_lights,
        };

        struct OwnedDraw {
            is_model: bool,
            is_contact_shadow: bool,
            model_asset_id: u32,
            prim_index: usize,
            mesh_slot: Option<usize>,
            dyn_vert_slot: Option<usize>,
            ubo: [u8; SCENE3D_UBO_BYTE_SIZE],
            shadow_ubo: [u8; SCENE3D_SHADOW_UBO_BYTE_SIZE],
            blend_mode: Scene3dBlendMode,
            double_sided: bool,
            mirrored: bool,
            cast_shadow: bool,
            sort_depth: f32,
            batch_slot: Option<usize>,
            custom_instance_slot: Option<usize>,
            instance_count: u32,
            material_slot: Option<usize>,
            texture_asset_id: Option<u32>,
            base_color_texture: Option<usize>,
            metallic_roughness_texture: Option<usize>,
            emissive_texture: Option<usize>,
            normal_texture: Option<usize>,
            occlusion_texture: Option<usize>,
        }
        impl OwnedDraw {
            #[allow(clippy::too_many_arguments)]
            fn simple(
                is_contact_shadow: bool,
                mesh_slot: Option<usize>,
                ubo: [u8; SCENE3D_UBO_BYTE_SIZE],
                shadow_ubo: [u8; SCENE3D_SHADOW_UBO_BYTE_SIZE],
                blend_mode: Scene3dBlendMode,
                double_sided: bool,
                mirrored: bool,
                cast_shadow: bool,
                sort_depth: f32,
                batch_slot: Option<usize>,
                custom_instance_slot: Option<usize>,
                instance_count: u32,
                material_slot: Option<usize>,
            ) -> Self {
                Self {
                    is_model: false,
                    is_contact_shadow,
                    model_asset_id: 0,
                    prim_index: 0,
                    mesh_slot,
                    dyn_vert_slot: None,
                    ubo,
                    shadow_ubo,
                    blend_mode,
                    double_sided,
                    mirrored,
                    cast_shadow,
                    sort_depth,
                    batch_slot,
                    custom_instance_slot,
                    instance_count,
                    material_slot,
                    texture_asset_id: None,
                    base_color_texture: None,
                    metallic_roughness_texture: None,
                    emissive_texture: None,
                    normal_texture: None,
                    occlusion_texture: None,
                }
            }

            #[allow(clippy::too_many_arguments)]
            fn model(
                asset_id: u32,
                draw: &nux_model3d::bake::BakedDraw,
                dyn_vert_slot: Option<usize>,
                ubo: [u8; SCENE3D_UBO_BYTE_SIZE],
                shadow_ubo: [u8; SCENE3D_SHADOW_UBO_BYTE_SIZE],
                alpha_mode: u8,
                double_sided: bool,
                mirrored: bool,
                cast_shadow: bool,
                sort_depth: f32,
                batch_slot: Option<usize>,
                custom_instance_slot: Option<usize>,
                instance_count: u32,
                material_slot: Option<usize>,
            ) -> Self {
                Self {
                    is_model: true,
                    is_contact_shadow: false,
                    model_asset_id: asset_id,
                    prim_index: draw.mesh_index,
                    mesh_slot: None,
                    dyn_vert_slot,
                    ubo,
                    shadow_ubo,
                    blend_mode: Scene3dBlendMode::from_alpha_mode(alpha_mode),
                    double_sided,
                    mirrored,
                    cast_shadow,
                    sort_depth,
                    batch_slot,
                    custom_instance_slot,
                    instance_count,
                    material_slot,
                    texture_asset_id: Some(asset_id),
                    base_color_texture: draw.base_color_texture,
                    metallic_roughness_texture: draw.metallic_roughness_texture,
                    emissive_texture: draw.emissive_texture,
                    normal_texture: draw.normal_texture,
                    occlusion_texture: draw.occlusion_texture,
                }
            }
        }

        // Compute aggregate dynamic/custom stream budget remaining after render targets,
        // referenced procedural mesh buffers, and base active instance buffers so deformed
        // glTF streams, sorted/split instance buffers, and contact-shadow streams stay
        // strictly inside 64 MiB.
        // Wrapped in a bounded convergence loop (at most 3 passes: slot override
        // -> default custom material -> built-in PBR) so if any lazy custom
        // `Material3d` variant (e.g. `mirrored = true` or a glTF-inherited blend
        // mode) fails GPU compilation — including on a newly exposed fallback
        // default material — we evict the failed material and rebuild draw
        // packets with exact PBR fallback alpha modes, culling, UBOs, and shadow
        // eligibility before `execute_pass`.
        let target_bytes = estimate_scene3d_resident_target_bytes(
            pixel_w,
            pixel_h,
            use_directional_shadow,
            sample_count,
            memoryless_targets,
        );
        let contact_shadow_quad_bytes = (self.contact_shadow_quad_vb.len() as u64)
            .saturating_add(self.contact_shadow_quad_ib.len() as u64);
        // Each invalidation strictly eliminates either instancing or the full
        // shader for at least one live material (`MAX_SCENE3D_MATERIALS == 128`),
        // so `2 * w.materials.len() + 1` guarantees convergence with zero stale
        // fallback draw packets ever reaching `execute_pass`.
        let max_rebuilds = w.materials.len().saturating_mul(2).saturating_add(1);
        let mut rebuild_attempt = 0usize;
        let (
            referenced_model_ids,
            dyn_streams,
            custom_instance_streams,
            owned_draws,
            entity_deform_fallbacks,
        ) = loop {
        let mut shadow_min = [f32::INFINITY; 3];
        let mut shadow_max = [f32::NEG_INFINITY; 3];
        let mut any_shadow_caster = false;
        let mut receiver_min = [f32::INFINITY; 3];
        let mut receiver_max = [f32::NEG_INFINITY; 3];
        let mut any_shadow_receiver = false;
        let mut remaining_extra_bytes = MAX_SCENE3D_AGGREGATE_GPU_BYTES
            .saturating_sub(target_bytes)
            .saturating_sub(procedural_mesh_bytes)
            .saturating_sub(active_instance_bytes);
        let mut remaining_dynamic_vertices =
            (remaining_extra_bytes / (PbrVertex::STRIDE_BYTES as u64)) as usize;
        let mut contact_shadow_quad_reserved = false;
        let mut entity_deform_fallbacks: Vec<(usize, Vec<usize>)> = Vec::new();

        const MAX_SKIN_PALETTE_INTERNER_BYTES: usize = 2 * 1024 * 1024;
        type DeformCacheKey = (u32, usize, usize, Option<u32>, Vec<u32>);
        type DeformCacheVal = (usize, [f32; 3], ([f32; 3], [f32; 3]));
        let mut deformed_cache: CompactKeyHashMap<DeformCacheKey, DeformCacheVal> =
            CompactKeyHashMap::new();
        let mut skin_palette_interner: CompactKeyHashMap<Vec<u32>, u32> = CompactKeyHashMap::new();
        let mut skin_palette_interner_bytes: usize = 0;
        let mut skin_bits_scratch: Vec<u32> = Vec::new();
        let mut next_skin_palette_id: u32 = 1;
        let canonical_bits = |vals: &[f32]| -> Vec<u32> {
            vals.iter()
                .map(|&v| {
                    if !v.is_finite() || v == 0.0 {
                        0u32
                    } else {
                        v.to_bits()
                    }
                })
                .collect()
        };

        let mut referenced_model_ids: Vec<u32> = Vec::new();
        let mut dyn_streams: Vec<Vec<u8>> = Vec::new();
        let mut custom_instance_streams: Vec<Vec<u8>> = Vec::new();
        let mut owned_draws: Vec<OwnedDraw> = Vec::new();

        let reserve_draw_ubo = |mat_slot: Option<usize>,
                                cast_shadow: bool,
                                alpha_blend: bool,
                                owned_len: usize,
                                remaining_extra: &mut u64,
                                remaining_dyn_verts: &mut usize|
         -> bool {
            if owned_len >= MAX_SCENE3D_DRAWS_PER_FRAME {
                return false;
            }
            let base = SCENE3D_UBO_BYTE_SIZE as u64;
            let shadow = if use_directional_shadow && cast_shadow && !alpha_blend {
                SCENE3D_SHADOW_UBO_BYTE_SIZE as u64
            } else {
                0
            };
            let custom = mat_slot
                .and_then(|ms| w.materials.get(ms))
                .map_or(0u64, |m| m.ubo_bytes.len() as u64);
            let cost = base.saturating_add(shadow).saturating_add(custom);
            if cost > *remaining_extra {
                return false;
            }
            *remaining_extra = remaining_extra.saturating_sub(cost);
            *remaining_dyn_verts = (*remaining_extra / (PbrVertex::STRIDE_BYTES as u64)) as usize;
            true
        };

        // 1. Entities
        for i in 0..w.alive.len() {
            if owned_draws.len() >= MAX_SCENE3D_DRAWS_PER_FRAME {
                break;
            }
            if !w.alive[i] || !w.visible[i] {
                continue;
            }
            let world_m = w.world_matrix[i];
            let entity_mirrored = model_math::determinant3(&world_m) < 0.0;
            let entity_tint = w.tint[i];
            let receive_shadow = w.receive_shadow[i];
            let cast_shadow = w.cast_shadow[i];
            let mut entity_contact_aabb: Option<([f32; 3], [f32; 3])> = None;

            match w.source[i] {
                EntityGeometrySource::Empty => {}
                EntityGeometrySource::Mesh(mh) if w.mesh_alive(mh) => {
                    let mesh_slot = mh.slot as usize;
                    let mat_slot = w.default_material[i]
                        .filter(|&m| w.material_renderable_with_gpu(m, Some((&self.gpu, sample_count))))
                        .map(|m| m.slot as usize);
                    let (alpha_mode, double_sided, alpha_cutoff) =
                        resolve_material_flags(&w, mat_slot, 0, false, 0.5);
                    let dir_cast_shadow = cast_shadow && !material_has_vertex_hook(&w, mat_slot);
                    if !reserve_draw_ubo(
                        mat_slot,
                        dir_cast_shadow,
                        alpha_mode >= 2,
                        owned_draws.len(),
                        &mut remaining_extra_bytes,
                        &mut remaining_dynamic_vertices,
                    ) {
                        continue;
                    }
                    if use_directional_shadow {
                        let (bmin, bmax) = w.world_aabb[i];
                        if dir_cast_shadow && alpha_mode < 2 {
                            expand_aabb_finite(
                                &mut shadow_min,
                                &mut shadow_max,
                                &mut any_shadow_caster,
                                bmin,
                                bmax,
                            );
                        }
                        if receive_shadow {
                            expand_aabb_finite(
                                &mut receiver_min,
                                &mut receiver_max,
                                &mut any_shadow_receiver,
                                bmin,
                                bmax,
                            );
                        }
                    }
                    let (ubo, shadow_ubo) = ubo_ctx.pack_mesh_ubos(
                        &world_m,
                        entity_tint,
                        alpha_mode,
                        alpha_cutoff,
                        receive_shadow,
                    );
                    let world_center = model_math::transform_point(
                        &world_m,
                        w.meshes[mesh_slot].mesh.local_center,
                    );
                    let depth = view_depth(&view, world_center);
                    owned_draws.push(OwnedDraw::simple(
                        false,
                        Some(mesh_slot),
                        ubo,
                        shadow_ubo,
                        Scene3dBlendMode::from_alpha_mode(alpha_mode),
                        double_sided,
                        entity_mirrored,
                        dir_cast_shadow,
                        depth,
                        None,
                        None,
                        1,
                        mat_slot,
                    ));
                }
                EntityGeometrySource::Model {
                    asset_id,
                    normalize,
                } => {
                    let Some(asset) = reg.models_by_id.get(&asset_id) else {
                        continue;
                    };
                    if !referenced_model_ids.contains(&asset_id) {
                        referenced_model_ids.push(asset_id);
                    }
                    let base_world = if normalize {
                        model_math::multiply(&world_m, &asset.baked.normalization_matrix())
                    } else {
                        world_m
                    };
                    let base_mirrored = model_math::determinant3(&base_world) < 0.0;
                    // Evaluate optional glTF animation / bone overrides / morph weights;
                    // skin palettes are prepared lazily ONLY for skins referenced by
                    // rendered primitives so unused skins and over-budget frames stay bounded.
                    let evaluated = w.anim_state[i].as_ref().map(|anim| {
                        let p = evaluate_entity_pose(&asset.model, anim);
                        let worlds = asset.model.world_matrices(&p.locals);
                        (worlds, p.weights)
                    });
                    let mut entity_skins: Vec<Option<(Vec<Matrix>, Option<u32>)>> =
                        if evaluated.is_some() {
                            vec![None; asset.model.skins.len()]
                        } else {
                            Vec::new()
                        };

                    let mut fallback_draws: Vec<usize> = Vec::new();
                    let mut ent_bmin = [f32::INFINITY; 3];
                    let mut ent_bmax = [f32::NEG_INFINITY; 3];
                    let mut ent_has_bounds = false;
                    for (draw_idx, draw) in asset.baked.draws.iter().enumerate() {
                        if owned_draws.len() >= MAX_SCENE3D_DRAWS_PER_FRAME {
                            break;
                        }
                        let baked_mesh = asset.baked.meshes.get(draw.mesh_index);
                        // Resolve named/indexed material slot overrides against the primitive's
                        // actual glTF `material` index (not draw ordinal) before reserving UBO budget.
                        let prim_material_idx = baked_mesh
                            .and_then(|bm| {
                                asset
                                    .model
                                    .meshes
                                    .get(bm.mesh)?
                                    .primitives
                                    .get(bm.primitive)
                            })
                            .and_then(|p| p.material)
                            .or_else(|| {
                                asset.model.draws.get(draw_idx).and_then(|md| {
                                    asset
                                        .model
                                        .meshes
                                        .get(md.mesh)?
                                        .primitives
                                        .get(md.primitive)?
                                        .material
                                })
                            });
                        let effective_slot_idx = prim_material_idx
                            .or_else(|| asset.model.materials.is_empty().then_some(0));
                        let mat_slot = effective_slot_idx
                            .and_then(|mi| w.slot_materials[i].get(&mi).copied())
                            .filter(|&m| w.material_renderable_with_gpu(m, Some((&self.gpu, sample_count))))
                            .or_else(|| {
                                w.default_material[i]
                                    .filter(|&m| w.material_renderable_with_gpu(m, Some((&self.gpu, sample_count))))
                            })
                            .map(|m| m.slot as usize);
                        let (alpha_mode, double_sided, alpha_cutoff) = resolve_material_flags(
                            &w,
                            mat_slot,
                            draw.alpha_mode,
                            draw.double_sided,
                            draw.alpha_cutoff,
                        );
                        let draw_dir_cast_shadow =
                            cast_shadow && !material_has_vertex_hook(&w, mat_slot);
                        if !reserve_draw_ubo(
                            mat_slot,
                            draw_dir_cast_shadow,
                            alpha_mode >= 2,
                            owned_draws.len(),
                            &mut remaining_extra_bytes,
                            &mut remaining_dynamic_vertices,
                        ) {
                            break;
                        }
                        let (node_world, draw_mirrored, dyn_slot, deformed_center, deformed_bounds) =
                            if let Some((ref worlds, ref weights)) = evaluated {
                                let prim_morphs =
                                    weights.get(draw.node).map(Vec::as_slice).unwrap_or(&[]);
                                let sampled_morph_bits = canonical_bits(prim_morphs);
                                if let Some(skin_idx) = draw.skin {
                                    let (slot, center, bounds_opt) = if skin_idx
                                        < entity_skins.len()
                                        && let Some(bm) = baked_mesh
                                        && let Some(prim) = asset
                                            .model
                                            .meshes
                                            .get(bm.mesh)
                                            .and_then(|m| m.primitives.get(bm.primitive))
                                    {
                                        let prim_vert_cap =
                                            remaining_dynamic_vertices.min(MAX_BAKED_VERTICES);
                                        if prim_vert_cap < prim.positions.len()
                                            && deformed_cache.is_empty()
                                        {
                                            fallback_draws.push(draw_idx);
                                            (None, None, None)
                                        } else {
                                            if entity_skins[skin_idx].is_none() {
                                                let mats =
                                                    skin_matrices(&asset.model, skin_idx, worlds);
                                                skin_bits_scratch.clear();
                                                skin_bits_scratch.reserve(mats.len() * 16);
                                                for m in &mats {
                                                    for &v in m {
                                                        skin_bits_scratch.push(
                                                            if !v.is_finite() || v == 0.0 {
                                                                0u32
                                                            } else {
                                                                v.to_bits()
                                                            },
                                                        );
                                                    }
                                                }
                                                let pid_opt = if let Some(&existing) =
                                                    skin_palette_interner.get(&skin_bits_scratch)
                                                {
                                                    Some(existing)
                                                } else {
                                                    let key_bytes = skin_bits_scratch
                                                        .len()
                                                        .saturating_mul(std::mem::size_of::<u32>());
                                                    if skin_palette_interner_bytes
                                                        .saturating_add(key_bytes)
                                                        <= MAX_SKIN_PALETTE_INTERNER_BYTES
                                                    {
                                                        let pid = next_skin_palette_id;
                                                        next_skin_palette_id =
                                                            next_skin_palette_id.saturating_add(1);
                                                        skin_palette_interner_bytes =
                                                            skin_palette_interner_bytes
                                                                .saturating_add(key_bytes);
                                                        skin_palette_interner
                                                            .insert(skin_bits_scratch.clone(), pid);
                                                        Some(pid)
                                                    } else {
                                                        None
                                                    }
                                                };
                                                entity_skins[skin_idx] = Some((mats, pid_opt));
                                            }
                                            let Some((mats, skin_pid_opt)) =
                                                entity_skins.get(skin_idx).and_then(Option::as_ref)
                                            else {
                                                continue;
                                            };
                                            let cache_key = skin_pid_opt.map(|skin_pid| {
                                                (
                                                    asset_id,
                                                    bm.mesh,
                                                    bm.primitive,
                                                    Some(skin_pid),
                                                    sampled_morph_bits,
                                                )
                                            });
                                            if let Some(ref key) = cache_key
                                                && let Some(&(
                                                    cached_slot,
                                                    cached_center,
                                                    cached_bounds,
                                                )) = deformed_cache.get(key)
                                            {
                                                (
                                                    Some(cached_slot),
                                                    Some(cached_center),
                                                    Some(cached_bounds),
                                                )
                                            } else {
                                                if let Some((s, center, dbounds)) =
                                                    bake_deformed_stream(
                                                        prim,
                                                        prim_morphs,
                                                        Some(mats.as_slice()),
                                                        prim_vert_cap,
                                                        &mut dyn_streams,
                                                        &mut remaining_extra_bytes,
                                                        &mut remaining_dynamic_vertices,
                                                    )
                                                {
                                                    if let Some(key) = cache_key {
                                                        deformed_cache
                                                            .insert(key, (s, center, dbounds));
                                                    }
                                                    (Some(s), Some(center), Some(dbounds))
                                                } else {
                                                    fallback_draws.push(draw_idx);
                                                    (None, None, None)
                                                }
                                            }
                                        }
                                    } else {
                                        (None, None, None)
                                    };
                                    (
                                        model_math::IDENTITY,
                                        base_mirrored ^ draw.mirrored,
                                        slot,
                                        center,
                                        bounds_opt,
                                    )
                                } else {
                                    let nw = worlds.get(draw.node).copied().unwrap_or(draw.world);
                                    let rest_weights = asset.model.rest_morph_weights(draw.node);
                                    let rest_bits = canonical_bits(&rest_weights);
                                    let needs_morph_deform = sampled_morph_bits != rest_bits;
                                    let (slot, center, bounds_opt) = if needs_morph_deform
                                        && let Some(bm) = baked_mesh
                                        && let Some(prim) = asset
                                            .model
                                            .meshes
                                            .get(bm.mesh)
                                            .and_then(|m| m.primitives.get(bm.primitive))
                                        && !prim.morph_targets.is_empty()
                                    {
                                        let key = (
                                            asset_id,
                                            bm.mesh,
                                            bm.primitive,
                                            None,
                                            sampled_morph_bits,
                                        );
                                        if let Some(&(cached_slot, cached_center, cached_bounds)) =
                                            deformed_cache.get(&key)
                                        {
                                            (
                                                Some(cached_slot),
                                                Some(cached_center),
                                                Some(cached_bounds),
                                            )
                                        } else {
                                            let prim_vert_cap =
                                                remaining_dynamic_vertices.min(MAX_BAKED_VERTICES);
                                            if let Some((s, center, dbounds)) =
                                                bake_deformed_stream(
                                                    prim,
                                                    prim_morphs,
                                                    None,
                                                    prim_vert_cap,
                                                    &mut dyn_streams,
                                                    &mut remaining_extra_bytes,
                                                    &mut remaining_dynamic_vertices,
                                                )
                                            {
                                                deformed_cache.insert(key, (s, center, dbounds));
                                                (Some(s), Some(center), Some(dbounds))
                                            } else {
                                                fallback_draws.push(draw_idx);
                                                (None, None, None)
                                            }
                                        }
                                    } else {
                                        (None, None, None)
                                    };
                                    let combined = model_math::multiply(&base_world, &nw);
                                    (
                                        nw,
                                        model_math::determinant3(&combined) < 0.0,
                                        slot,
                                        center,
                                        bounds_opt,
                                    )
                                }
                            } else {
                                let mir = if draw.skin.is_some() {
                                    base_mirrored ^ draw.mirrored
                                } else {
                                    let combined = model_math::multiply(&base_world, &draw.world);
                                    model_math::determinant3(&combined) < 0.0
                                };
                                (draw.world, mir, None, None, None)
                            };
                        let draw_world = model_math::multiply(&base_world, &node_world);
                        if ((use_directional_shadow && (cast_shadow || receive_shadow))
                            || (use_contact_shadow && cast_shadow))
                            && let Some((pmin, pmax)) = deformed_bounds.or_else(|| {
                                reg.model_prim_bounds
                                    .get(&asset_id)
                                    .and_then(|v| v.get(draw.mesh_index))
                                    .copied()
                            })
                        {
                            let (wbmin, wbmax) = spatial::transform_aabb(pmin, pmax, &draw_world);
                            if wbmin.iter().all(|v| v.is_finite())
                                && wbmax.iter().all(|v| v.is_finite())
                            {
                                if cast_shadow {
                                    expand_aabb_finite(
                                        &mut ent_bmin,
                                        &mut ent_bmax,
                                        &mut ent_has_bounds,
                                        wbmin,
                                        wbmax,
                                    );
                                    if use_directional_shadow
                                        && draw_dir_cast_shadow
                                        && alpha_mode < 2
                                    {
                                        expand_aabb_finite(
                                            &mut shadow_min,
                                            &mut shadow_max,
                                            &mut any_shadow_caster,
                                            wbmin,
                                            wbmax,
                                        );
                                    }
                                }
                                if use_directional_shadow && receive_shadow {
                                    expand_aabb_finite(
                                        &mut receiver_min,
                                        &mut receiver_max,
                                        &mut any_shadow_receiver,
                                        wbmin,
                                        wbmax,
                                    );
                                }
                            }
                        }
                        let base_col = [
                            draw.base_color[0] * entity_tint[0],
                            draw.base_color[1] * entity_tint[1],
                            draw.base_color[2] * entity_tint[2],
                            draw.base_color[3] * entity_tint[3],
                        ];
                        let (ubo, shadow_ubo) = ubo_ctx.pack_model_ubos(
                            &draw_world,
                            draw,
                            base_col,
                            alpha_mode,
                            alpha_cutoff,
                            receive_shadow,
                        );
                        let local_center = deformed_center
                            .unwrap_or_else(|| baked_mesh.map_or([0.0; 3], |m| m.local_center));
                        let world_center = model_math::transform_point(&draw_world, local_center);
                        let depth = view_depth(&view, world_center);
                        owned_draws.push(OwnedDraw::model(
                            asset_id,
                            draw,
                            dyn_slot,
                            ubo,
                            shadow_ubo,
                            alpha_mode,
                            double_sided,
                            draw_mirrored,
                            draw_dir_cast_shadow,
                            depth,
                            None,
                            None,
                            1,
                            mat_slot,
                        ));
                    }
                    if ent_has_bounds {
                        entity_contact_aabb = Some((ent_bmin, ent_bmax));
                    }
                    if evaluated.is_some() || !w.deform_fallback_draws[i].is_empty() {
                        entity_deform_fallbacks.push((i, fallback_draws));
                    }
                }
                _ => {}
            }

            // Ground contact-shadow quad beneath each shadow-casting entity when `shadow="contact"`.
            let entity_has_live_geometry = geometry_source_is_live(&w, &reg, w.source[i]);
            let contact_quad_extra = if contact_shadow_quad_reserved {
                0
            } else {
                contact_shadow_quad_bytes
            };
            if use_contact_shadow
                && cast_shadow
                && entity_has_live_geometry
                && (SCENE3D_UBO_BYTE_SIZE as u64).saturating_add(contact_quad_extra)
                    <= remaining_extra_bytes
                && reserve_draw_ubo(
                    None,
                    false,
                    true,
                    owned_draws.len(),
                    &mut remaining_extra_bytes,
                    &mut remaining_dynamic_vertices,
                )
            {
                if contact_quad_extra > 0 {
                    remaining_extra_bytes =
                        remaining_extra_bytes.saturating_sub(contact_quad_extra);
                    remaining_dynamic_vertices =
                        (remaining_extra_bytes / (PbrVertex::STRIDE_BYTES as u64)) as usize;
                    contact_shadow_quad_reserved = true;
                }
                let (bmin, bmax) = entity_contact_aabb.unwrap_or(w.world_aabb[i]);
                if let Some((cx, y, cz, sx, sz)) = contact_shadow_dims(bmin, bmax) {
                    let cs_world: Matrix = [
                        sx, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, sz, 0.0, cx, y, cz, 1.0,
                    ];
                    let (ubo, shadow_ubo) = ubo_ctx.pack_contact_shadow_ubos(&cs_world);
                    owned_draws.push(OwnedDraw::simple(
                        true,
                        None,
                        ubo,
                        shadow_ubo,
                        Scene3dBlendMode::AlphaBlend,
                        false,
                        false,
                        false,
                        view_depth(&view, [cx, y, cz]),
                        None,
                        None,
                        1,
                        None,
                    ));
                }
            }
        }

        // 2. Instanced Batches (`InstanceBatch3D`)
        // Build ONE bounded, sorted, deduplicated table of `(depth, source_id)` across all
        // transparent entities, batches, and sibling model primitives (capped at 32,768 samples
        // = 256 KiB max) so overlapping transparent draws — including sibling primitives within
        // the same instanced glTF model — interleave in strict back-to-front order without
        // unbounded allocation or per-batch cloning/re-sorting.
        const MAX_ALPHA_SPLIT_DEPTHS: usize = 32_768;
        struct BatchPrep {
            lmin: [f32; 3],
            lmax: [f32; 3],
            mat_slot: Option<usize>,
            cache: BatchStreamCache,
            /// Base source ID assigned to this batch's first alpha-blended draw.
            alpha_source_base: u32,
            /// Number of alpha-blended draw sources owned by this batch.
            alpha_draw_count: u32,
        }
        let mut batch_prep: Vec<Option<BatchPrep>> = Vec::with_capacity(w.batches.len());
        let entity_alpha_count = owned_draws.iter().filter(|d| d.blend_mode.is_transparent()).count();
        let mut next_alpha_source_id: u32 = 1;
        let mut total_alpha_sources = entity_alpha_count;
        let mut draw_budget_probe = MAX_SCENE3D_DRAWS_PER_FRAME.saturating_sub(owned_draws.len());
        for b in &w.batches {
            if !b.alive || !b.visible || b.active_count == 0 || draw_budget_probe == 0 {
                batch_prep.push(None);
                continue;
            }
            // Resolve instanced material fallback ONCE so transparency prepass,
            // render flags, UBO reservation, and shadow eligibility match the
            // pipeline `Scene3dGpuCache::execute_pass` actually executes.
            let mat_slot = b
                .material
                .filter(|&m| w.material_renderable_instanced_with_gpu(m, Some((&self.gpu, sample_count))))
                .map(|m| m.slot as usize);
            let (lmin, lmax) = batch_source_local_bounds(&w, &reg, b.source);
            let batch_center = [
                (lmin[0] + lmax[0]) * 0.5,
                (lmin[1] + lmax[1]) * 0.5,
                (lmin[2] + lmax[2]) * 0.5,
            ];
            let cache = BatchStreamCache::new(&b.data, b.active_count, batch_center, &view);
            let alpha_source_base = next_alpha_source_id;
            let mut alpha_draw_count: u32 = 0;
            match b.source {
                EntityGeometrySource::Mesh(mh) if w.mesh_alive(mh) => {
                    draw_budget_probe = draw_budget_probe.saturating_sub(1);
                    if resolve_material_flags(&w, mat_slot, 0, false, 0.5).0 >= 2 {
                        alpha_draw_count = 1;
                    }
                }
                EntityGeometrySource::Model { asset_id, .. } => {
                    if let Some(asset) = reg.models_by_id.get(&asset_id) {
                        for draw in asset.baked.draws.iter().take(draw_budget_probe) {
                            draw_budget_probe = draw_budget_probe.saturating_sub(1);
                            if resolve_material_flags(
                                &w,
                                mat_slot,
                                draw.alpha_mode,
                                draw.double_sided,
                                draw.alpha_cutoff,
                            )
                            .0 >= 2
                            {
                                alpha_draw_count = alpha_draw_count.saturating_add(1);
                            }
                        }
                    }
                }
                _ => {}
            }
            next_alpha_source_id = next_alpha_source_id.saturating_add(alpha_draw_count);
            total_alpha_sources = total_alpha_sources.saturating_add(alpha_draw_count as usize);
            batch_prep.push(Some(BatchPrep {
                lmin,
                lmax,
                mat_slot,
                cache,
                alpha_source_base,
                alpha_draw_count,
            }));
        }

        // Only allocate and populate `all_alpha_depths` when >= 2 transparent sources exist
        // (an entity + a batch, >= 2 batches, or >= 2 transparent primitives in one model batch).
        let mut all_alpha_depths: Vec<(f32, u32)> = Vec::new();
        if total_alpha_sources > 1 {
            all_alpha_depths.reserve(entity_alpha_count.min(MAX_ALPHA_SPLIT_DEPTHS));
            for d in &owned_draws {
                if d.blend_mode.is_transparent() {
                    if all_alpha_depths.len() >= MAX_ALPHA_SPLIT_DEPTHS {
                        break;
                    }
                    all_alpha_depths.push((
                        if d.sort_depth.is_finite() {
                            d.sort_depth
                        } else {
                            0.0
                        },
                        0,
                    ));
                }
            }
            'collect_batch_depths: for (bi, b) in w.batches.iter().enumerate() {
                if all_alpha_depths.len() >= MAX_ALPHA_SPLIT_DEPTHS {
                    break;
                }
                let Some(prep) = batch_prep[bi].as_ref() else {
                    continue;
                };
                if prep.alpha_draw_count == 0 {
                    continue;
                }
                let mat_slot = prep.mat_slot;
                let mut src_id = prep.alpha_source_base;
                match b.source {
                    EntityGeometrySource::Mesh(mh) if w.mesh_alive(mh) => {
                        let take_n = MAX_ALPHA_SPLIT_DEPTHS.saturating_sub(all_alpha_depths.len());
                        all_alpha_depths.extend(
                            prep.cache
                                .all_entries
                                .iter()
                                .take(take_n)
                                .map(|&(_, d, _)| (d, src_id)),
                        );
                    }
                    EntityGeometrySource::Model {
                        asset_id,
                        normalize,
                    } => {
                        if let Some(asset) = reg.models_by_id.get(&asset_id) {
                            let norm_mat = if normalize {
                                asset.baked.normalization_matrix()
                            } else {
                                model_math::IDENTITY
                            };
                            let stride = SCENE3D_INSTANCE_STRIDE as usize;
                            let cap = b.active_count.min(b.data.len() / stride);
                            let mut seen_alpha = 0u32;
                            for draw in &asset.baked.draws {
                                if seen_alpha >= prep.alpha_draw_count {
                                    break;
                                }
                                if resolve_material_flags(
                                    &w,
                                    mat_slot,
                                    draw.alpha_mode,
                                    draw.double_sided,
                                    draw.alpha_cutoff,
                                )
                                .0 >= 2
                                {
                                    let draw_model = model_math::multiply(&norm_mat, &draw.world);
                                    let prim_local = asset
                                        .baked
                                        .meshes
                                        .get(draw.mesh_index)
                                        .map_or([0.0; 3], |m| m.local_center);
                                    let prim_center =
                                        model_math::transform_point(&draw_model, prim_local);
                                    for idx in 0..cap {
                                        if all_alpha_depths.len() >= MAX_ALPHA_SPLIT_DEPTHS {
                                            break 'collect_batch_depths;
                                        }
                                        let inst_m = extract_instance_matrix(&b.data, idx);
                                        let wp = model_math::transform_point(&inst_m, prim_center);
                                        let d = view_depth(&view, wp);
                                        all_alpha_depths
                                            .push((if d.is_finite() { d } else { 0.0 }, src_id));
                                    }
                                    src_id = src_id.saturating_add(1);
                                    seen_alpha = seen_alpha.saturating_add(1);
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            // Sort ONCE and compact duplicate depths into unique keys (marking any depth
            // shared by >= 2 distinct sources with `u32::MAX` so every source splits around it).
            crate::compact_sort::sort_by(&mut all_alpha_depths, |a, b| {
                a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1))
            });
            let mut write = 0usize;
            for read in 0..all_alpha_depths.len() {
                let (d, src) = all_alpha_depths[read];
                if write > 0 && all_alpha_depths[write - 1].0.to_bits() == d.to_bits() {
                    if all_alpha_depths[write - 1].1 != src {
                        all_alpha_depths[write - 1].1 = u32::MAX;
                    }
                } else {
                    all_alpha_depths[write] = (d, src);
                    write += 1;
                }
            }
            all_alpha_depths.truncate(write);
        }

        for (bi, b) in w.batches.iter().enumerate() {
            if owned_draws.len() >= MAX_SCENE3D_DRAWS_PER_FRAME {
                break;
            }
            let Some(prep) = batch_prep.get_mut(bi).and_then(Option::as_mut) else {
                continue;
            };
            let (lmin, lmax, mat_slot, alpha_source_base) =
                (prep.lmin, prep.lmax, prep.mat_slot, prep.alpha_source_base);
            let batch_cache = &mut prep.cache;
            let batch_draws_before = owned_draws.len();
            match b.source {
                EntityGeometrySource::Mesh(mh) if w.mesh_alive(mh) => {
                    let (alpha_mode, double_sided, alpha_cutoff) =
                        resolve_material_flags(&w, mat_slot, 0, false, 0.5);
                    let (ubo, shadow_ubo) = ubo_ctx.pack_mesh_ubos(
                        &model_math::IDENTITY,
                        [1.0; 4],
                        alpha_mode,
                        alpha_cutoff,
                        true,
                    );
                    let remaining_draws =
                        MAX_SCENE3D_DRAWS_PER_FRAME.saturating_sub(owned_draws.len());
                    let subdraws = batch_cache.subdraws_tagged(
                        &b.data,
                        bi,
                        alpha_mode >= 2,
                        &all_alpha_depths,
                        alpha_source_base,
                        remaining_draws,
                        &mut custom_instance_streams,
                        &mut remaining_extra_bytes,
                    );
                    let batch_dir_cast_shadow =
                        b.cast_shadow && !material_has_vertex_hook(&w, mat_slot);
                    for sub in subdraws {
                        if !reserve_draw_ubo(
                            mat_slot,
                            batch_dir_cast_shadow,
                            alpha_mode >= 2,
                            owned_draws.len(),
                            &mut remaining_extra_bytes,
                            &mut remaining_dynamic_vertices,
                        ) {
                            break;
                        }
                        owned_draws.push(OwnedDraw::simple(
                            false,
                            Some(mh.slot as usize),
                            ubo,
                            shadow_ubo,
                            Scene3dBlendMode::from_alpha_mode(alpha_mode),
                            double_sided,
                            sub.mirrored_flip,
                            batch_dir_cast_shadow,
                            sub.sort_depth,
                            sub.batch_slot,
                            sub.custom_instance_slot,
                            sub.instance_count,
                            mat_slot,
                        ));
                    }
                }
                EntityGeometrySource::Model {
                    asset_id,
                    normalize,
                } => {
                    let Some(asset) = reg.models_by_id.get(&asset_id) else {
                        continue;
                    };
                    if !referenced_model_ids.contains(&asset_id) {
                        referenced_model_ids.push(asset_id);
                    }
                    let norm_mat = if normalize {
                        asset.baked.normalization_matrix()
                    } else {
                        model_math::IDENTITY
                    };
                    let mut next_prim_src_id = alpha_source_base;
                    for draw in &asset.baked.draws {
                        if owned_draws.len() >= MAX_SCENE3D_DRAWS_PER_FRAME {
                            break;
                        }
                        let draw_model = model_math::multiply(&norm_mat, &draw.world);
                        let (alpha_mode, double_sided, alpha_cutoff) = resolve_material_flags(
                            &w,
                            mat_slot,
                            draw.alpha_mode,
                            draw.double_sided,
                            draw.alpha_cutoff,
                        );
                        let (ubo, shadow_ubo) = ubo_ctx.pack_model_ubos(
                            &draw_model,
                            draw,
                            draw.base_color,
                            alpha_mode,
                            alpha_cutoff,
                            true,
                        );
                        let remaining_draws =
                            MAX_SCENE3D_DRAWS_PER_FRAME.saturating_sub(owned_draws.len());
                        let subdraws = if alpha_mode >= 2 {
                            let my_src_id = next_prim_src_id;
                            next_prim_src_id = next_prim_src_id.saturating_add(1);
                            // Compute primitive-specific transformed center so distinct
                            // transparent primitives inside one instanced glTF model sort
                            // accurately against each other and intervening transparent entities.
                            let prim_local = asset
                                .baked
                                .meshes
                                .get(draw.mesh_index)
                                .map_or([0.0; 3], |m| m.local_center);
                            let prim_center = model_math::transform_point(&draw_model, prim_local);
                            let mut prim_cache =
                                BatchStreamCache::new(&b.data, b.active_count, prim_center, &view);
                            prim_cache.subdraws_tagged(
                                &b.data,
                                bi,
                                true,
                                &all_alpha_depths,
                                my_src_id,
                                remaining_draws,
                                &mut custom_instance_streams,
                                &mut remaining_extra_bytes,
                            )
                        } else {
                            batch_cache.subdraws(
                                &b.data,
                                bi,
                                false,
                                &[],
                                remaining_draws,
                                &mut custom_instance_streams,
                                &mut remaining_extra_bytes,
                            )
                        };
                        let batch_dir_cast_shadow =
                            b.cast_shadow && !material_has_vertex_hook(&w, mat_slot);
                        for sub in subdraws {
                            if !reserve_draw_ubo(
                                mat_slot,
                                batch_dir_cast_shadow,
                                alpha_mode >= 2,
                                owned_draws.len(),
                                &mut remaining_extra_bytes,
                                &mut remaining_dynamic_vertices,
                            ) {
                                break;
                            }
                            owned_draws.push(OwnedDraw::model(
                                asset_id,
                                draw,
                                None,
                                ubo,
                                shadow_ubo,
                                alpha_mode,
                                double_sided,
                                draw.mirrored ^ sub.mirrored_flip,
                                batch_dir_cast_shadow,
                                sub.sort_depth,
                                sub.batch_slot,
                                sub.custom_instance_slot,
                                sub.instance_count,
                                mat_slot,
                            ));
                        }
                    }
                }
                _ => {}
            }

            // Expand directional shadow frustum: keep caster XY tight over non-blended
            // shadow-casting instances while extending light-space depth to cover all
            // shadow-receiving batch instances.
            let batch_has_opaque_shadow = owned_draws[batch_draws_before..]
                .iter()
                .any(|d| d.cast_shadow && !d.blend_mode.is_transparent());
            let batch_emitted_any = owned_draws.len() > batch_draws_before;
            if use_directional_shadow && batch_emitted_any {
                let batch_casts = b.cast_shadow && batch_has_opaque_shadow;
                let (caster_lmin, caster_lmax) = if batch_casts {
                    match b.source {
                        EntityGeometrySource::Model {
                            asset_id,
                            normalize,
                        } => {
                            let mut om_min = [f32::INFINITY; 3];
                            let mut om_max = [f32::NEG_INFINITY; 3];
                            let mut om_any = false;
                            if let Some(asset) = reg.models_by_id.get(&asset_id) {
                                let norm_mat = if normalize {
                                    asset.baked.normalization_matrix()
                                } else {
                                    model_math::IDENTITY
                                };
                                for draw in &asset.baked.draws {
                                    if resolve_material_flags(
                                        &w,
                                        mat_slot,
                                        draw.alpha_mode,
                                        draw.double_sided,
                                        draw.alpha_cutoff,
                                    )
                                    .0 >= 2
                                    {
                                        continue;
                                    }
                                    if let Some((pmin, pmax)) = reg
                                        .model_prim_bounds
                                        .get(&asset_id)
                                        .and_then(|v| v.get(draw.mesh_index))
                                        .copied()
                                    {
                                        let draw_model =
                                            model_math::multiply(&norm_mat, &draw.world);
                                        let (tbmin, tbmax) =
                                            spatial::transform_aabb(pmin, pmax, &draw_model);
                                        expand_aabb_finite(
                                            &mut om_min,
                                            &mut om_max,
                                            &mut om_any,
                                            tbmin,
                                            tbmax,
                                        );
                                    }
                                }
                            }
                            if om_any {
                                (om_min, om_max)
                            } else {
                                (lmin, lmax)
                            }
                        }
                        _ => (lmin, lmax),
                    }
                } else {
                    (lmin, lmax)
                };
                let stride = SCENE3D_INSTANCE_STRIDE as usize;
                for inst_idx in 0..b.active_count {
                    if (inst_idx + 1) * stride > b.data.len() {
                        break;
                    }
                    let inst_m = extract_instance_matrix(&b.data, inst_idx);
                    let (rbmin, rbmax) = spatial::transform_aabb(lmin, lmax, &inst_m);
                    expand_aabb_finite(
                        &mut receiver_min,
                        &mut receiver_max,
                        &mut any_shadow_receiver,
                        rbmin,
                        rbmax,
                    );
                    if batch_casts {
                        let (bmin, bmax) = if caster_lmin == lmin && caster_lmax == lmax {
                            (rbmin, rbmax)
                        } else {
                            spatial::transform_aabb(caster_lmin, caster_lmax, &inst_m)
                        };
                        expand_aabb_finite(
                            &mut shadow_min,
                            &mut shadow_max,
                            &mut any_shadow_caster,
                            bmin,
                            bmax,
                        );
                    }
                }
            }

            // Instanced contact-shadow quads for shadow-casting batches when `shadow="contact"`.
            let batch_has_live_geometry = geometry_source_is_live(&w, &reg, b.source);
            let batch_contact_quad_extra = if contact_shadow_quad_reserved {
                0
            } else {
                contact_shadow_quad_bytes
            };
            let cs_needed_bytes = (b.active_count as u64)
                .saturating_mul(u64::from(SCENE3D_INSTANCE_STRIDE))
                .saturating_add(SCENE3D_UBO_BYTE_SIZE as u64)
                .saturating_add(batch_contact_quad_extra);
            if use_contact_shadow
                && b.cast_shadow
                && batch_has_live_geometry
                && owned_draws.len() < MAX_SCENE3D_DRAWS_PER_FRAME
                && cs_needed_bytes <= remaining_extra_bytes
            {
                let stride = SCENE3D_INSTANCE_STRIDE as usize;
                let mut cs_inst_bytes = Vec::with_capacity(b.active_count * stride);
                let mut depth_sum = 0.0f32;
                let mut count_valid = 0u32;
                for inst_idx in 0..b.active_count {
                    let inst_m = extract_instance_matrix(&b.data, inst_idx);
                    let (bmin, bmax) = spatial::transform_aabb(lmin, lmax, &inst_m);
                    let Some((cx, y, cz, sx, sz)) = contact_shadow_dims(bmin, bmax) else {
                        continue;
                    };
                    let record: [f32; 20] = [
                        sx, 0.0, 0.0, cx, 0.0, 1.0, 0.0, y, 0.0, 0.0, sz, cz, 1.0, 1.0, 1.0, 1.0,
                        0.0, 0.0, 0.0, 0.0,
                    ];
                    for f in record {
                        cs_inst_bytes.extend_from_slice(&f.to_le_bytes());
                    }
                    depth_sum += view_depth(&view, [cx, y, cz]);
                    count_valid += 1;
                }
                if count_valid > 0 {
                    remaining_extra_bytes = remaining_extra_bytes
                        .saturating_sub(cs_inst_bytes.len() as u64)
                        .saturating_sub(SCENE3D_UBO_BYTE_SIZE as u64)
                        .saturating_sub(batch_contact_quad_extra);
                    remaining_dynamic_vertices =
                        (remaining_extra_bytes / (PbrVertex::STRIDE_BYTES as u64)) as usize;
                    if batch_contact_quad_extra > 0 {
                        contact_shadow_quad_reserved = true;
                    }
                    let cs_slot = custom_instance_streams.len();
                    custom_instance_streams.push(cs_inst_bytes);
                    let (ubo, shadow_ubo) =
                        ubo_ctx.pack_contact_shadow_ubos(&model_math::IDENTITY);
                    owned_draws.push(OwnedDraw::simple(
                        true,
                        None,
                        ubo,
                        shadow_ubo,
                        Scene3dBlendMode::AlphaBlend,
                        false,
                        false,
                        false,
                        depth_sum / (count_valid as f32),
                        None,
                        Some(cs_slot),
                        count_valid,
                        None,
                    ));
                }
            }
        }

        // Patch directional shadow view-projection matrix into all emitted UBOs using
        // the exact world bounds of shadow-casting draws (reusing deformed bounds from above).
        if let Some(sdir) = shadow_dir.filter(|_| use_directional_shadow) {
            let final_shadow_vp = compute_directional_shadow_vp_from_bounds(
                shadow_min,
                shadow_max,
                any_shadow_caster,
                receiver_min,
                receiver_max,
                any_shadow_receiver,
                sdir,
            );
            let mut svp_bytes = [0u8; 64];
            let mut svp_off = 0usize;
            write_f32_slice(&mut svp_bytes, &mut svp_off, &final_shadow_vp);
            for d in &mut owned_draws {
                d.ubo[128..192].copy_from_slice(&svp_bytes);
                d.shadow_ubo[0..64].copy_from_slice(&svp_bytes);
            }
        }

        let mut draw_variants_by_asset: Vec<(u32, Vec<CustomMaterialVariantSpec>)> = Vec::new();
        for d in &owned_draws {
            let Some(mslot) = d.material_slot else {
                continue;
            };
            let Some(mat) = w.materials.get(mslot) else {
                continue;
            };
            let instanced = (d.custom_instance_slot.is_some() || d.batch_slot.is_some())
                && d.instance_count > 0;
            let variant = CustomMaterialVariantSpec {
                blend_mode: d.blend_mode,
                double_sided: d.double_sided,
                mirrored: d.mirrored,
                instanced,
            };
            if let Some((_, list)) = draw_variants_by_asset
                .iter_mut()
                .find(|(aid, _)| *aid == mat.shader_asset_id)
            {
                if !list.contains(&variant) {
                    list.push(variant);
                }
            } else {
                draw_variants_by_asset.push((mat.shader_asset_id, vec![variant]));
            }
        }
        let draw_specs: Vec<CustomMaterialPrepareSpec<'_>> = draw_variants_by_asset
            .into_iter()
            .filter_map(|(aid, required_variants)| {
                let sh = reg.shaders_by_id.get(&aid)?;
                Some(CustomMaterialPrepareSpec {
                    asset_id: aid,
                    artifact_bytes: &sh.artifact_bytes,
                    provenance: sh.provenance.as_ref(),
                    required_variants,
                })
            })
            .collect();
        if !draw_specs.is_empty()
            && self
                .gpu
                .prepare_custom_materials_for_samples(factory, &draw_specs, sample_count)
            && rebuild_attempt < max_rebuilds
        {
            rebuild_attempt = rebuild_attempt.saturating_add(1);
            continue;
        }
        break (
            referenced_model_ids,
            dyn_streams,
            custom_instance_streams,
            owned_draws,
            entity_deform_fallbacks,
        );
        };

        // Build borrowed GPU upload views for all referenced GLB assets.
        let map_wrap = |wrap: GlWrap| match wrap {
            GlWrap::Repeat => Model3dAddressMode::Repeat,
            GlWrap::MirroredRepeat => Model3dAddressMode::MirroredRepeat,
            GlWrap::ClampToEdge => Model3dAddressMode::ClampToEdge,
        };
        let map_filter = |f: GlFilter| match f {
            GlFilter::Nearest => Model3dFilterMode::Nearest,
            GlFilter::Linear => Model3dFilterMode::Linear,
        };
        struct AssetViewScratch<'a> {
            asset_id: u32,
            prims: Vec<Model3dMeshPrimitiveData<'a>>,
            images: Vec<Model3dImageData<'a>>,
            textures: Vec<Model3dTextureData>,
        }
        let mut asset_scratches: Vec<AssetViewScratch<'_>> =
            Vec::with_capacity(referenced_model_ids.len());
        for &aid in &referenced_model_ids {
            let Some(asset) = reg.models_by_id.get(&aid) else {
                continue;
            };
            let prims = asset
                .baked_bytes
                .iter()
                .map(|b| Model3dMeshPrimitiveData {
                    vertex_bytes: &b.vertex_bytes,
                    index_bytes: &b.index_bytes,
                    index_count: b.index_count,
                })
                .collect();
            let images = asset
                .baked
                .images
                .iter()
                .map(|img| match img {
                    Some(d) => Model3dImageData {
                        width: d.width,
                        height: d.height,
                        rgba_pixels: &d.pixels,
                    },
                    None => Model3dImageData {
                        width: 0,
                        height: 0,
                        rgba_pixels: &[],
                    },
                })
                .collect();
            let textures = asset
                .model
                .textures
                .iter()
                .map(|t| Model3dTextureData {
                    image_index: t.image,
                    sampler: Model3dSamplerSpec {
                        wrap_u: map_wrap(t.sampler.wrap_s),
                        wrap_v: map_wrap(t.sampler.wrap_t),
                        min_filter: map_filter(t.sampler.min_filter),
                        mag_filter: map_filter(t.sampler.mag_filter),
                        mipmap_filter: t.sampler.mipmap_filter.map(map_filter),
                    },
                })
                .collect();
            asset_scratches.push(AssetViewScratch {
                asset_id: aid,
                prims,
                images,
                textures,
            });
        }
        let asset_uploads: Vec<Scene3dAssetUpload<'_>> = asset_scratches
            .iter()
            .map(|s| Scene3dAssetUpload {
                asset_id: s.asset_id,
                primitives: &s.prims,
                images: &s.images,
                textures: &s.textures,
            })
            .collect();

        // Resolve custom Material3D user texture bindings (images + live video frames).
        let mut draw_tex_lists: Vec<Vec<ShaderHookTextureBinding<'_>>> =
            Vec::with_capacity(owned_draws.len());
        let mut observed_video_frames: SharedU64Map<VideoId, (Option<usize>, u64)> =
            SharedU64Map::new();
        for d in &owned_draws {
            let mut list = Vec::new();
            if let Some(mslot) = d.material_slot {
                let mat = &w.materials[mslot];
                for (binding, (_, img_ref)) in mat.image_bindings.iter() {
                    if let Some(img) = reg.resolve_image(img_ref) {
                        list.push(ShaderHookTextureBinding {
                            binding,
                            image: img.as_ref(),
                        });
                    }
                }
                for (binding, &(_, vid)) in mat.video_bindings.iter() {
                    let frame_opt = videos.render_image_for_video(vid);
                    observed_video_frames.insert(
                        vid,
                        (
                            frame_opt.map(|f| f.image_identity()),
                            videos.frame_revision(vid),
                        ),
                    );
                    if let Some(frame) = frame_opt {
                        list.push(ShaderHookTextureBinding {
                            binding,
                            image: frame,
                        });
                    }
                }
            }
            draw_tex_lists.push(list);
        }

        let mut rendered_mesh_slots: Vec<usize> = Vec::new();
        let mut rendered_cached_batch_slots: Vec<usize> = Vec::new();
        let pass_draws: Vec<Scene3dPassDraw<'_>> = owned_draws
            .iter()
            .enumerate()
            .map(|(di, d)| {
                let geometry = if d.is_contact_shadow {
                    Scene3dGeometryRef::ProceduralMesh {
                        mesh_id: CONTACT_SHADOW_MESH_ID,
                        revision: 1,
                        vertex_bytes: &self.contact_shadow_quad_vb,
                        index_bytes: &self.contact_shadow_quad_ib,
                        index_count: self.contact_shadow_quad_indices,
                    }
                } else if d.is_model {
                    Scene3dGeometryRef::ModelPrimitive {
                        asset_id: d.model_asset_id,
                        primitive_index: d.prim_index,
                        dynamic_vertex_bytes: d
                            .dyn_vert_slot
                            .and_then(|s| dyn_streams.get(s))
                            .map(Vec::as_slice),
                    }
                } else {
                    let slot = d.mesh_slot.unwrap_or(0);
                    rendered_mesh_slots.push(slot);
                    let mesh = &w.meshes[slot];
                    Scene3dGeometryRef::ProceduralMesh {
                        mesh_id: mesh.gpu_mesh_id,
                        revision: mesh.revision,
                        vertex_bytes: &mesh.vertex_bytes,
                        index_bytes: &mesh.index_bytes,
                        index_count: mesh.mesh.indices.len() as u32,
                    }
                };
                let (instance_bytes, instance_cache_key, instance_count) =
                    if let Some(cs) = d.custom_instance_slot {
                        (
                            custom_instance_streams.get(cs).map(Vec::as_slice),
                            None,
                            d.instance_count,
                        )
                    } else if let Some(bi) = d.batch_slot {
                        rendered_cached_batch_slots.push(bi);
                        let b = &w.batches[bi];
                        let bytes_len = b.active_count * (SCENE3D_INSTANCE_STRIDE as usize);
                        (
                            Some(&b.data[..bytes_len]),
                            Some((b.gpu_batch_id, b.revision)),
                            d.instance_count,
                        )
                    } else {
                        (None, None, 1)
                    };
                let custom_material = d.material_slot.and_then(|mslot| {
                    let mat = &w.materials[mslot];
                    let shader = reg.shaders_by_id.get(&mat.shader_asset_id)?;
                    if shader.interface.hook_kind != ShaderHookKind::Material3d {
                        return None;
                    }
                    Some(Scene3dMaterialShader {
                        asset_id: mat.shader_asset_id,
                        artifact_bytes: &shader.artifact_bytes,
                        provenance: shader.provenance.clone(),
                        interface: &shader.interface,
                        inputs_ubo: &mat.ubo_bytes,
                        user_textures: &draw_tex_lists[di],
                    })
                });
                Scene3dPassDraw {
                    geometry,
                    ubo_bytes: &d.ubo,
                    shadow_ubo_bytes: &d.shadow_ubo,
                    blend_mode: d.blend_mode,
                    double_sided: d.double_sided,
                    mirrored: d.mirrored,
                    cast_shadow: d.cast_shadow,
                    sort_depth: d.sort_depth,
                    instance_bytes,
                    instance_cache_key,
                    instance_count,
                    custom_material,
                    texture_asset_id: d.texture_asset_id,
                    base_color_texture: d.base_color_texture,
                    metallic_roughness_texture: d.metallic_roughness_texture,
                    emissive_texture: d.emissive_texture,
                    normal_texture: d.normal_texture,
                    occlusion_texture: d.occlusion_texture,
                    use_contact_shadow_texture: d.is_contact_shadow,
                }
            })
            .collect();

        let contact_shadow_image = if use_contact_shadow {
            Some(Model3dImageData {
                width: self.contact_shadow_image.width,
                height: self.contact_shadow_image.height,
                rgba_pixels: &self.contact_shadow_image.pixels,
            })
        } else {
            None
        };

        let pass_params = Scene3dPassParams {
            pbr_shader_rstb: scene3d_pbr_shader_rstb(),
            shadow_shader_rstb: if use_directional_shadow {
                scene3d_shadow_shader_rstb()
            } else {
                &[]
            },
            assets: &asset_uploads,
            draws: &pass_draws,
            width: pixel_w,
            height: pixel_h,
            clear_color,
            directional_shadow: use_directional_shadow,
            contact_shadow_image,
            sample_count,
        };

        let (rendered, err) = match self.gpu.execute_pass(
            factory,
            &mut self.entries[id.as_usize()].surface,
            &pass_params,
        ) {
            Ok(canvas) => (canvas, None),
            Err(e) => (None, Some(ScriptError::Runtime(e))),
        };
        drop(pass_draws);
        drop(draw_tex_lists);
        drop(asset_uploads);
        drop(asset_scratches);
        drop(w);
        drop(reg);

        if !rendered_mesh_slots.is_empty() || !rendered_cached_batch_slots.is_empty() {
            let surface_ref = &self.entries[id.as_usize()].surface;
            let mut w_up = world_rc.borrow_mut();
            for slot in rendered_mesh_slots {
                if let Some(m) = w_up.meshes.get_mut(slot)
                    && m.alive
                    && surface_ref.has_procedural_mesh(m.gpu_mesh_id)
                {
                    m.gpu_uploaded = true;
                }
            }
            for slot in rendered_cached_batch_slots {
                if let Some(b) = w_up.batches.get_mut(slot)
                    && b.alive
                    && surface_ref.has_instance_batch(b.gpu_batch_id)
                {
                    b.gpu_uploaded = true;
                }
            }
        }

        if err.is_none() {
            if rendered.is_some() {
                // Only clear dirty flags, commit deformation fallbacks, and record
                // video frames when a GPU pass actually rendered a new canvas;
                // headless/recording factories return `Ok(None)` and must leave
                // rendering and CPU picking state unchanged.
                let mut w_mut = world_rc.borrow_mut();
                for (idx, fb) in entity_deform_fallbacks {
                    if idx < w_mut.deform_fallback_draws.len()
                        && w_mut.deform_fallback_draws[idx] != fb
                    {
                        w_mut.deform_fallback_draws[idx] = fb;
                        w_mut.anim_bounds_dirty[idx] = true;
                    }
                }
                w_mut.dirty_render = false;
                for b in &mut w_mut.batches {
                    b.dirty = false;
                }
                let failure_gen = self.gpu.custom_material_failure_generation();
                if let Some(e_mut) = self.entries.get_mut(id.as_usize()) {
                    e_mut.draw_count = e_mut.draw_count.saturating_add(1);
                    e_mut.last_video_frames = observed_video_frames;
                    e_mut.last_custom_material_failure_generation = failure_gen;
                }
            }
        } else if let Some(e_mut) = self.entries.get_mut(id.as_usize()) {
            // Keep dirty flags set so a transient failure retries on the next draw.
            e_mut.last_error = err;
        }

        if let Some(canvas) = rendered {
            if self.flush_ore_before_draw
                && let Some(host) = factory.canvas_content_host()
                && host.borrow().supports_interleaved_ore()
            {
                host.borrow_mut().hoist_independent_ore(&canvas, ore_begin);
            }
            return Some(crate::shader::RenderedOreCanvas {
                canvas,
                active_width: pixel_w,
                active_height: pixel_h,
            });
        }
        None
    }
}

impl Default for Scene3dTable {
    fn default() -> Self {
        Self::new()
    }
}

fn has_foreign_depth_between(tagged: &[(f32, u32)], my_src: u32, cur_d: f32, prev_d: f32) -> bool {
    if tagged.is_empty() || !(prev_d > cur_d) {
        return false;
    }
    let mut pos = tagged.partition_point(|&(s, _)| s <= cur_d);
    while let Some(&(s, src)) = tagged.get(pos) {
        if s > prev_d {
            return false;
        }
        if src != my_src {
            return true;
        }
        pos += 1;
    }
    false
}

#[inline]
fn material_has_vertex_hook(w: &Scene3dWorld, mat_slot: Option<usize>) -> bool {
    mat_slot.is_some_and(|mslot| {
        w.materials[mslot].shader_asset_id != u32::MAX
            && w.materials[mslot].shader_flags.has_vertex_hook
    })
}

fn resolve_material_flags(
    w: &Scene3dWorld,
    mat_slot: Option<usize>,
    default_alpha_mode: u8,
    default_double_sided: bool,
    default_alpha_cutoff: f32,
) -> (u8, bool, f32) {
    let (alpha_mode, double_sided) = if let Some(mslot) = mat_slot
        && w.materials[mslot].shader_asset_id != u32::MAX
    {
        let m = &w.materials[mslot];
        // Honor the custom Material3D shader's reflected NXIF v3 flags as defaults
        // before applying explicit per-instance Luau overrides.
        (
            m.alpha_mode_override.unwrap_or(m.shader_flags.alpha_mode),
            m.double_sided_override
                .unwrap_or(m.shader_flags.double_sided),
        )
    } else {
        (default_alpha_mode, default_double_sided)
    };
    let alpha_cutoff = if alpha_mode == 1 {
        if default_alpha_mode == 1 {
            default_alpha_cutoff
        } else {
            0.5
        }
    } else {
        default_alpha_cutoff
    };
    (alpha_mode, double_sided, alpha_cutoff)
}

fn read_f32_le(bytes: &[u8], off: usize) -> f32 {
    if off + 4 <= bytes.len() {
        f32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
    } else {
        0.0
    }
}

fn extract_instance_matrix(data: &[u8], index: usize) -> Matrix {
    let base = index * (SCENE3D_INSTANCE_STRIDE as usize);
    let r0x = read_f32_le(data, base);
    let r0y = read_f32_le(data, base + 4);
    let r0z = read_f32_le(data, base + 8);
    let r0w = read_f32_le(data, base + 12);
    let r1x = read_f32_le(data, base + 16);
    let r1y = read_f32_le(data, base + 20);
    let r1z = read_f32_le(data, base + 24);
    let r1w = read_f32_le(data, base + 28);
    let r2x = read_f32_le(data, base + 32);
    let r2y = read_f32_le(data, base + 36);
    let r2z = read_f32_le(data, base + 40);
    let r2w = read_f32_le(data, base + 44);
    [
        r0x, r1x, r2x, 0.0, r0y, r1y, r2y, 0.0, r0z, r1z, r2z, 0.0, r0w, r1w, r2w, 1.0,
    ]
}

fn batch_source_local_bounds(
    w: &Scene3dWorld,
    reg: &Scene3dAssetRegistry,
    source: EntityGeometrySource,
) -> ([f32; 3], [f32; 3]) {
    match source {
        EntityGeometrySource::Mesh(mh) if w.mesh_alive(mh) => {
            let b = w.meshes[mh.slot as usize].bounds;
            if b.is_empty() {
                ([-0.5; 3], [0.5; 3])
            } else {
                (b.min, b.max)
            }
        }
        EntityGeometrySource::Model {
            asset_id,
            normalize,
        } => {
            if let Some(asset) = reg.models_by_id.get(&asset_id) {
                if normalize {
                    (asset.baked.norm_min, asset.baked.norm_max)
                } else if !asset.model.bounds.is_empty() {
                    (asset.model.bounds.min, asset.model.bounds.max)
                } else {
                    ([-0.5; 3], [0.5; 3])
                }
            } else {
                ([-0.5; 3], [0.5; 3])
            }
        }
        _ => ([-0.5; 3], [0.5; 3]),
    }
}

#[derive(Clone)]
struct BatchSubDraw {
    mirrored_flip: bool,
    sort_depth: f32,
    batch_slot: Option<usize>,
    custom_instance_slot: Option<usize>,
    instance_count: u32,
}

/// Per-batch cached polarity classification and budgeted split/sorted instance
/// streams, shared across all primitives of a batched GLB model so a multi-primitive
/// transparent or reflected model allocates at most one stream per polarity/run.
struct BatchStreamCache {
    active_count: usize,
    all_depth: f32,
    pos_depth: f32,
    neg_depth: f32,
    all_entries: Vec<(usize, f32, bool)>,
    pos_depths: Vec<(usize, f32)>,
    neg_depths: Vec<(usize, f32)>,
    all_sorted: Option<Option<usize>>,
    pos_unsorted: Option<Option<usize>>,
    neg_unsorted: Option<Option<usize>>,
    pos_sorted: Option<Option<usize>>,
    neg_sorted: Option<Option<usize>>,
    mixed_alpha_runs: Option<Option<Vec<BatchSubDraw>>>,
}

impl BatchStreamCache {
    fn new(data: &[u8], active_count: usize, local_center: [f32; 3], view: &Matrix) -> Self {
        let stride = SCENE3D_INSTANCE_STRIDE as usize;
        let cap = active_count.min(data.len() / stride);
        let mut all_entries = Vec::with_capacity(cap);
        let mut pos_depths = Vec::with_capacity(cap);
        let mut neg_depths = Vec::new();
        let mut all_sum = 0.0f32;
        let mut pos_sum = 0.0f32;
        let mut neg_sum = 0.0f32;
        for idx in 0..cap {
            let inst_m = extract_instance_matrix(data, idx);
            let wp = model_math::transform_point(&inst_m, local_center);
            let d = view_depth(view, wp);
            let d_clean = if d.is_finite() { d } else { 0.0 };
            let is_neg = model_math::determinant3(&inst_m) < 0.0;
            all_sum += d_clean;
            all_entries.push((idx, d_clean, is_neg));
            if is_neg {
                neg_sum += d_clean;
                neg_depths.push((idx, d_clean));
            } else {
                pos_sum += d_clean;
                pos_depths.push((idx, d_clean));
            }
        }
        let all_depth = if !all_entries.is_empty() {
            all_sum / (all_entries.len() as f32)
        } else {
            0.0
        };
        let pos_depth = if !pos_depths.is_empty() {
            pos_sum / (pos_depths.len() as f32)
        } else {
            0.0
        };
        let neg_depth = if !neg_depths.is_empty() {
            neg_sum / (neg_depths.len() as f32)
        } else {
            0.0
        };
        Self {
            active_count: cap,
            all_depth,
            pos_depth,
            neg_depth,
            all_entries,
            pos_depths,
            neg_depths,
            all_sorted: None,
            pos_unsorted: None,
            neg_unsorted: None,
            pos_sorted: None,
            neg_sorted: None,
            mixed_alpha_runs: None,
        }
    }

    fn build_stream(
        data: &[u8],
        entries: &[(usize, f32)],
        sort_back_to_front: bool,
        out_streams: &mut Vec<Vec<u8>>,
        remaining_bytes: &mut u64,
    ) -> Option<usize> {
        if entries.is_empty() {
            return None;
        }
        let stride = SCENE3D_INSTANCE_STRIDE as usize;
        let needed = (entries.len() as u64) * (stride as u64);
        if needed > *remaining_bytes {
            return None;
        }
        let mut ordered: Vec<(usize, f32)> = entries.to_vec();
        if sort_back_to_front && ordered.len() > 1 {
            crate::compact_sort::sort_by(&mut ordered, |a, b| b.1.total_cmp(&a.1));
        }
        let mut bytes = Vec::with_capacity(ordered.len() * stride);
        for (idx, _) in ordered {
            let start = idx * stride;
            bytes.extend_from_slice(&data[start..start + stride]);
        }
        *remaining_bytes = remaining_bytes.saturating_sub(bytes.len() as u64);
        let slot = out_streams.len();
        out_streams.push(bytes);
        Some(slot)
    }

    #[allow(clippy::too_many_arguments)]
    fn subdraws(
        &mut self,
        data: &[u8],
        batch_slot: usize,
        alpha_blend: bool,
        split_depths: &[f32],
        max_subdraws: usize,
        out_streams: &mut Vec<Vec<u8>>,
        remaining_bytes: &mut u64,
    ) -> Vec<BatchSubDraw> {
        self.subdraws_with_split(
            data,
            batch_slot,
            alpha_blend,
            |cur_d, prev_d| {
                if split_depths.is_empty() || !(prev_d > cur_d) {
                    return false;
                }
                let pos = split_depths.partition_point(|&s| s <= cur_d);
                split_depths.get(pos).is_some_and(|&s| s <= prev_d)
            },
            max_subdraws,
            out_streams,
            remaining_bytes,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn subdraws_tagged(
        &mut self,
        data: &[u8],
        batch_slot: usize,
        alpha_blend: bool,
        tagged_depths: &[(f32, u32)],
        my_source_id: u32,
        max_subdraws: usize,
        out_streams: &mut Vec<Vec<u8>>,
        remaining_bytes: &mut u64,
    ) -> Vec<BatchSubDraw> {
        self.subdraws_with_split(
            data,
            batch_slot,
            alpha_blend,
            |cur_d, prev_d| has_foreign_depth_between(tagged_depths, my_source_id, cur_d, prev_d),
            max_subdraws,
            out_streams,
            remaining_bytes,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn subdraws_with_split(
        &mut self,
        data: &[u8],
        batch_slot: usize,
        alpha_blend: bool,
        should_split: impl Fn(f32, f32) -> bool,
        max_subdraws: usize,
        out_streams: &mut Vec<Vec<u8>>,
        remaining_bytes: &mut u64,
    ) -> Vec<BatchSubDraw> {
        if self.active_count == 0 || max_subdraws == 0 {
            return Vec::new();
        }
        let all_pos = self.neg_depths.is_empty();
        let all_neg = self.pos_depths.is_empty();
        let stride = u64::from(SCENE3D_INSTANCE_STRIDE);

        // Even for double-sided materials, `scene3d_pbr.wgsl::fs_main` uses
        // `front_facing` to orient lighting normals, so reflected (`det < 0`)
        // instances must always use flipped winding and split from positive ones.
        // For blended materials, sort back-to-front and split whenever winding
        // polarity flips OR another transparent draw's depth falls between
        // consecutive instances (`cur_d < s <= prev_d`) so overlapping transparent
        // batches, sibling model primitives, and entities composite in strict
        // back-to-front order.
        if alpha_blend {
            if self.active_count == 1 && (all_pos || all_neg) {
                return vec![BatchSubDraw {
                    mirrored_flip: all_neg,
                    sort_depth: self.all_depth,
                    batch_slot: Some(batch_slot),
                    custom_instance_slot: None,
                    instance_count: 1,
                }];
            }
            if let Some(cached_opt) = self.mixed_alpha_runs.as_ref() {
                if let Some(runs) = cached_opt
                    && runs.len() <= max_subdraws
                {
                    return runs.clone();
                }
            } else {
                let mut sorted = self.all_entries.clone();
                crate::compact_sort::sort_by(&mut sorted, |a, b| b.1.total_cmp(&a.1));
                let mut run_ranges: Vec<(usize, usize, bool)> = Vec::new();
                let mut run_start = 0usize;
                while run_start < sorted.len() {
                    let pol = sorted[run_start].2;
                    let mut run_end = run_start + 1;
                    while run_end < sorted.len() {
                        if sorted[run_end].2 != pol {
                            break;
                        }
                        let prev_d = sorted[run_end - 1].1;
                        let cur_d = sorted[run_end].1;
                        if should_split(cur_d, prev_d) {
                            break;
                        }
                        run_end += 1;
                    }
                    run_ranges.push((run_start, run_end, pol));
                    run_start = run_end;
                }
                let total_bytes = (sorted.len() as u64) * stride;
                if run_ranges.len() <= max_subdraws && total_bytes <= *remaining_bytes {
                    let stride_usize = SCENE3D_INSTANCE_STRIDE as usize;
                    let mut subdraws = Vec::with_capacity(run_ranges.len());
                    for (start, end, is_neg) in run_ranges {
                        let slice = &sorted[start..end];
                        let mut bytes = Vec::with_capacity(slice.len() * stride_usize);
                        let mut depth_sum = 0.0f32;
                        for &(idx, d, _) in slice {
                            let off = idx * stride_usize;
                            bytes.extend_from_slice(&data[off..off + stride_usize]);
                            depth_sum += d;
                        }
                        *remaining_bytes = remaining_bytes.saturating_sub(bytes.len() as u64);
                        let slot = out_streams.len();
                        out_streams.push(bytes);
                        subdraws.push(BatchSubDraw {
                            mirrored_flip: is_neg,
                            sort_depth: depth_sum / (slice.len() as f32),
                            batch_slot: None,
                            custom_instance_slot: Some(slot),
                            instance_count: slice.len() as u32,
                        });
                    }
                    self.mixed_alpha_runs = Some(Some(subdraws.clone()));
                    return subdraws;
                } else {
                    self.mixed_alpha_runs = Some(None);
                }
            }
            if all_pos || all_neg {
                let custom_slot = if let Some(cached) = self.all_sorted {
                    cached
                } else {
                    let flat: Vec<(usize, f32)> =
                        self.all_entries.iter().map(|&(i, d, _)| (i, d)).collect();
                    let s = Self::build_stream(data, &flat, true, out_streams, remaining_bytes);
                    self.all_sorted = Some(s);
                    s
                };
                return vec![BatchSubDraw {
                    mirrored_flip: all_neg,
                    sort_depth: self.all_depth,
                    batch_slot: if custom_slot.is_some() {
                        None
                    } else {
                        Some(batch_slot)
                    },
                    custom_instance_slot: custom_slot,
                    instance_count: self.active_count as u32,
                }];
            }
        }

        if all_pos || all_neg {
            return vec![BatchSubDraw {
                mirrored_flip: all_neg,
                sort_depth: self.all_depth,
                batch_slot: Some(batch_slot),
                custom_instance_slot: None,
                instance_count: self.active_count as u32,
            }];
        }

        if max_subdraws < 2 {
            return vec![BatchSubDraw {
                mirrored_flip: false,
                sort_depth: self.all_depth,
                batch_slot: Some(batch_slot),
                custom_instance_slot: None,
                instance_count: self.active_count as u32,
            }];
        }

        // Mixed positive + negative determinant instances (opaque/masked, or alpha
        // fallback when contiguous runs exceed the draw budget): split into two
        // cached sub-streams with opposite face winding.
        // Verify aggregate capacity for both halves up front before allocating so
        // an out-of-budget second half never leaves an orphaned first stream.
        let need_pos = if alpha_blend {
            self.pos_sorted.is_none()
        } else {
            self.pos_unsorted.is_none()
        };
        let need_neg = if alpha_blend {
            self.neg_sorted.is_none()
        } else {
            self.neg_unsorted.is_none()
        };
        let pair_needed = (if need_pos {
            (self.pos_depths.len() as u64) * stride
        } else {
            0
        })
        .saturating_add(if need_neg {
            (self.neg_depths.len() as u64) * stride
        } else {
            0
        });
        if pair_needed > *remaining_bytes {
            return vec![BatchSubDraw {
                mirrored_flip: false,
                sort_depth: self.all_depth,
                batch_slot: Some(batch_slot),
                custom_instance_slot: None,
                instance_count: self.active_count as u32,
            }];
        }
        let pos_slot = if alpha_blend {
            if let Some(cached) = self.pos_sorted {
                cached
            } else {
                let s =
                    Self::build_stream(data, &self.pos_depths, true, out_streams, remaining_bytes);
                self.pos_sorted = Some(s);
                s
            }
        } else if let Some(cached) = self.pos_unsorted {
            cached
        } else {
            let s = Self::build_stream(data, &self.pos_depths, false, out_streams, remaining_bytes);
            self.pos_unsorted = Some(s);
            s
        };
        let neg_slot = if alpha_blend {
            if let Some(cached) = self.neg_sorted {
                cached
            } else {
                let s =
                    Self::build_stream(data, &self.neg_depths, true, out_streams, remaining_bytes);
                self.neg_sorted = Some(s);
                s
            }
        } else if let Some(cached) = self.neg_unsorted {
            cached
        } else {
            let s = Self::build_stream(data, &self.neg_depths, false, out_streams, remaining_bytes);
            self.neg_unsorted = Some(s);
            s
        };

        if let (Some(ps), Some(ns)) = (pos_slot, neg_slot) {
            vec![
                BatchSubDraw {
                    mirrored_flip: false,
                    sort_depth: self.pos_depth,
                    batch_slot: None,
                    custom_instance_slot: Some(ps),
                    instance_count: self.pos_depths.len() as u32,
                },
                BatchSubDraw {
                    mirrored_flip: true,
                    sort_depth: self.neg_depth,
                    batch_slot: None,
                    custom_instance_slot: Some(ns),
                    instance_count: self.neg_depths.len() as u32,
                },
            ]
        } else {
            // Budget exhausted for split streams: fall back safely to the base stream.
            vec![BatchSubDraw {
                mirrored_flip: false,
                sort_depth: self.all_depth,
                batch_slot: Some(batch_slot),
                custom_instance_slot: None,
                instance_count: self.active_count as u32,
            }]
        }
    }
}

fn normalize3_or(v: [f32; 3], fallback: [f32; 3]) -> [f32; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len.is_finite() && len > 1e-6 {
        [v[0] / len, v[1] / len, v[2] / len]
    } else {
        fallback
    }
}

fn view_depth(view: &Matrix, pos: [f32; 3]) -> f32 {
    let vz = view[2] * pos[0] + view[6] * pos[1] + view[10] * pos[2] + view[14];
    -vz
}

fn project_aabb_along_dir(
    bmin: [f32; 3],
    bmax: [f32; 3],
    origin: [f32; 3],
    dir: [f32; 3],
) -> (f32, f32) {
    let mut lo = 0.0f32;
    let mut hi = 0.0f32;
    for c in 0..3 {
        let a = (bmin[c] - origin[c]) * dir[c];
        let b = (bmax[c] - origin[c]) * dir[c];
        lo += a.min(b);
        hi += a.max(b);
    }
    (lo, hi)
}

fn compute_directional_shadow_vp_from_bounds(
    caster_min: [f32; 3],
    caster_max: [f32; 3],
    any_caster: bool,
    receiver_min: [f32; 3],
    receiver_max: [f32; 3],
    any_receiver: bool,
    light_dir: [f32; 3],
) -> Matrix {
    let (center, radius) = if any_caster {
        let c = [
            (caster_min[0] + caster_max[0]) * 0.5,
            (caster_min[1] + caster_max[1]) * 0.5,
            (caster_min[2] + caster_max[2]) * 0.5,
        ];
        let ext = [
            (caster_max[0] - caster_min[0]) * 0.5,
            (caster_max[1] - caster_min[1]) * 0.5,
            (caster_max[2] - caster_min[2]) * 0.5,
        ];
        let r = (ext[0] * ext[0] + ext[1] * ext[1] + ext[2] * ext[2])
            .sqrt()
            .clamp(1.0, 80.0);
        (c, r)
    } else {
        ([0.0; 3], 6.0)
    };
    let d = normalize3_or(light_dir, [-0.5, -0.85, -0.5]);
    // Keep XY ortho extent tightly fitted to casters while extending light-space
    // depth `[near, far]` to cover both casters and shadow receivers so detached
    // objects cast shadows cleanly onto distant ground planes.
    let (caster_lo, caster_hi) = if any_caster {
        project_aabb_along_dir(caster_min, caster_max, center, d)
    } else {
        (-radius, radius)
    };
    let max_rel_depth = if any_receiver {
        let (_, recv_hi) = project_aabb_along_dir(receiver_min, receiver_max, center, d);
        caster_hi.max(recv_hi)
    } else {
        caster_hi
    };
    let back_dist = ((-caster_lo).max(radius) + radius * 1.5).min(500.0);
    let eye = [
        center[0] - d[0] * back_dist,
        center[1] - d[1] * back_dist,
        center[2] - d[2] * back_dist,
    ];
    let up = if d[1].abs() > 0.95 {
        [0.0, 0.0, 1.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let v = spatial::look_at_matrix(eye, center, up);
    let extent = radius * 1.25;
    let near = (back_dist + caster_lo - radius * 0.25).max(0.1);
    let far = (back_dist + max_rel_depth + radius * 0.5)
        .max(near + radius * 4.0)
        .min(near + 500.0);
    let p = spatial::ortho_matrix(extent, extent, near, far);
    model_math::multiply(&p, &v)
}

fn studio_rig_colors(preset: Model3dEnvironmentPreset) -> ([f32; 4], [f32; 4], [f32; 4]) {
    match preset {
        Model3dEnvironmentPreset::Studio => (
            [1.0, 0.98, 0.95, 2.6],
            [0.72, 0.84, 1.0, 1.15],
            [0.95, 0.97, 1.0, 1.35],
        ),
        Model3dEnvironmentPreset::Warm => (
            [1.0, 0.86, 0.68, 2.8],
            [0.95, 0.72, 0.55, 1.05],
            [1.0, 0.92, 0.78, 1.2],
        ),
        Model3dEnvironmentPreset::Cool => (
            [0.82, 0.92, 1.0, 2.6],
            [0.52, 0.72, 0.98, 1.25],
            [0.75, 0.88, 1.0, 1.4],
        ),
        Model3dEnvironmentPreset::Dark => (
            [0.92, 0.94, 1.0, 1.85],
            [0.25, 0.30, 0.42, 0.55],
            [0.55, 0.70, 0.98, 1.65],
        ),
        Model3dEnvironmentPreset::Sunset => (
            [1.0, 0.58, 0.28, 3.0],
            [0.48, 0.36, 0.78, 1.1],
            [1.0, 0.74, 0.48, 1.5],
        ),
        Model3dEnvironmentPreset::Neon => (
            [0.12, 0.95, 1.0, 2.6],
            [1.0, 0.18, 0.82, 1.75],
            [0.52, 0.28, 1.0, 1.85],
        ),
    }
}

#[inline(never)]
fn expand_aabb_finite(
    min: &mut [f32; 3],
    max: &mut [f32; 3],
    any: &mut bool,
    bmin: [f32; 3],
    bmax: [f32; 3],
) {
    if bmin.iter().all(|v| v.is_finite()) && bmax.iter().all(|v| v.is_finite()) {
        for c in 0..3 {
            min[c] = min[c].min(bmin[c]);
            max[c] = max[c].max(bmax[c]);
        }
        *any = true;
    }
}

#[inline(never)]
fn geometry_source_is_live(
    w: &Scene3dWorld,
    reg: &Scene3dAssetRegistry,
    source: EntityGeometrySource,
) -> bool {
    match source {
        EntityGeometrySource::Empty => false,
        EntityGeometrySource::Mesh(mh) => w.mesh_alive(mh),
        EntityGeometrySource::Model { asset_id, .. } => reg.models_by_id.contains_key(&asset_id),
    }
}

#[inline(never)]
fn contact_shadow_dims(bmin: [f32; 3], bmax: [f32; 3]) -> Option<(f32, f32, f32, f32, f32)> {
    if !bmin.iter().all(|v| v.is_finite()) || !bmax.iter().all(|v| v.is_finite()) {
        return None;
    }
    let cx = 0.5 * (bmin[0] + bmax[0]);
    let cz = 0.5 * (bmin[2] + bmax[2]);
    let y = bmin[1] - 0.003;
    let sx = ((bmax[0] - bmin[0]) * 0.5).max(0.15) * 2.9;
    let sz = ((bmax[2] - bmin[2]) * 0.5).max(0.15) * 2.9;
    Some((cx, y, cz, sx, sz))
}

#[inline(never)]
fn bake_deformed_stream(
    prim: &nux_model3d::Primitive,
    prim_morphs: &[f32],
    skin_mats: Option<&[Matrix]>,
    prim_vert_cap: usize,
    dyn_streams: &mut Vec<Vec<u8>>,
    remaining_extra_bytes: &mut u64,
    remaining_dynamic_vertices: &mut usize,
) -> Option<(usize, [f32; 3], ([f32; 3], [f32; 3]))> {
    let morph_opt = (!prim_morphs.is_empty()).then_some(prim_morphs);
    let (verts, _, center) =
        bake_primitive_deformed(prim, morph_opt, skin_mats, prim_vert_cap, MAX_BAKED_INDICES)
            .ok()?;
    let mut vb = Vec::with_capacity(verts.len() * PbrVertex::STRIDE_BYTES);
    let mut dmin = [f32::INFINITY; 3];
    let mut dmax = [f32::NEG_INFINITY; 3];
    let mut dany = false;
    for v in &verts {
        vb.extend_from_slice(&v.to_le_bytes());
        if v.position.iter().all(|c| c.is_finite()) {
            for c in 0..3 {
                dmin[c] = dmin[c].min(v.position[c]);
                dmax[c] = dmax[c].max(v.position[c]);
            }
            dany = true;
        }
    }
    let dbounds = if dany {
        (dmin, dmax)
    } else {
        ([-0.5; 3], [0.5; 3])
    };
    *remaining_extra_bytes = remaining_extra_bytes.saturating_sub(vb.len() as u64);
    *remaining_dynamic_vertices =
        (*remaining_extra_bytes / (PbrVertex::STRIDE_BYTES as u64)) as usize;
    let s = dyn_streams.len();
    dyn_streams.push(vb);
    Some((s, center, dbounds))
}

struct Scene3dFrameUboCtx {
    view_proj: Matrix,
    shadow_view_proj: Matrix,
    camera_pos: [f32; 3],
    exposure: f32,
    frame_info: [f32; 4],
    tone_mapping: f32,
    key_color: [f32; 4],
    fill_color: [f32; 4],
    rim_color: [f32; 4],
    use_directional_shadow: bool,
    packed_lights: [[f32; 16]; 4],
}

impl Scene3dFrameUboCtx {
    #[inline(never)]
    fn pack_mesh_ubos(
        &self,
        model: &Matrix,
        tint: [f32; 4],
        alpha_mode: u8,
        alpha_cutoff: f32,
        receive_shadow: bool,
    ) -> ([u8; SCENE3D_UBO_BYTE_SIZE], [u8; SCENE3D_SHADOW_UBO_BYTE_SIZE]) {
        let ubo = pack_scene3d_ubo(
            &self.view_proj,
            model,
            &self.shadow_view_proj,
            self.camera_pos,
            self.exposure,
            self.frame_info,
            tint,
            [0.0, 0.0, 0.0, 0.0],
            [0.5, alpha_cutoff, self.tone_mapping, alpha_mode as f32],
            self.key_color,
            self.fill_color,
            self.rim_color,
            [[0.0, 0.0, 1.0, 1.0]; 5],
            [0.0; 4],
            [0.0, 1.0, 1.0, 0.0],
            [0.0; 4],
            [
                if self.use_directional_shadow { 1.0 } else { 0.0 },
                0.0025,
                1.0 / 1024.0,
                if receive_shadow { 1.0 } else { 0.0 },
            ],
            &self.packed_lights,
        );
        let shadow_ubo = pack_shadow_ubo(
            &self.shadow_view_proj,
            model,
            [0.0, 0.0, 1.0, 1.0],
            alpha_mode,
            alpha_cutoff,
            tint[3],
            0.0,
            0,
        );
        (ubo, shadow_ubo)
    }

    #[inline(never)]
    fn pack_model_ubos(
        &self,
        model: &Matrix,
        draw: &nux_model3d::bake::BakedDraw,
        base_col: [f32; 4],
        alpha_mode: u8,
        alpha_cutoff: f32,
        receive_shadow: bool,
    ) -> ([u8; SCENE3D_UBO_BYTE_SIZE], [u8; SCENE3D_SHADOW_UBO_BYTE_SIZE]) {
        let ubo = pack_scene3d_ubo(
            &self.view_proj,
            model,
            &self.shadow_view_proj,
            self.camera_pos,
            self.exposure,
            self.frame_info,
            base_col,
            [
                draw.emissive[0],
                draw.emissive[1],
                draw.emissive[2],
                draw.metallic,
            ],
            [
                draw.roughness,
                alpha_cutoff,
                self.tone_mapping,
                alpha_mode as f32,
            ],
            self.key_color,
            self.fill_color,
            self.rim_color,
            [
                draw.base_uv_xform,
                draw.mr_uv_xform,
                draw.emissive_uv_xform,
                draw.normal_uv_xform,
                draw.occlusion_uv_xform,
            ],
            draw.uv_rotations,
            [
                draw.occlusion_uv_rotation,
                draw.normal_scale,
                draw.occlusion_strength,
                draw.occlusion_tex_coord as f32,
            ],
            [
                draw.base_tex_coord as f32,
                draw.mr_tex_coord as f32,
                draw.emissive_tex_coord as f32,
                draw.normal_tex_coord as f32,
            ],
            [
                if self.use_directional_shadow { 1.0 } else { 0.0 },
                0.0025,
                1.0 / 1024.0,
                if receive_shadow { 1.0 } else { 0.0 },
            ],
            &self.packed_lights,
        );
        let shadow_ubo = pack_shadow_ubo(
            &self.shadow_view_proj,
            model,
            draw.base_uv_xform,
            alpha_mode,
            alpha_cutoff,
            base_col[3],
            draw.uv_rotations[0],
            draw.base_tex_coord,
        );
        (ubo, shadow_ubo)
    }

    #[inline(never)]
    fn pack_contact_shadow_ubos(
        &self,
        model: &Matrix,
    ) -> ([u8; SCENE3D_UBO_BYTE_SIZE], [u8; SCENE3D_SHADOW_UBO_BYTE_SIZE]) {
        let ubo = pack_scene3d_ubo(
            &self.view_proj,
            model,
            &self.shadow_view_proj,
            self.camera_pos,
            0.0,
            self.frame_info,
            [0.0, 0.0, 0.0, 1.0],
            [0.0, 0.0, 0.0, 0.0],
            [1.0, 0.5, self.tone_mapping, 2.0],
            self.key_color,
            self.fill_color,
            self.rim_color,
            [[0.0, 0.0, 1.0, 1.0]; 5],
            [0.0; 4],
            [0.0, 1.0, 1.0, 0.0],
            [0.0; 4],
            [0.0, 0.0025, 1.0 / 1024.0, 0.0],
            &self.packed_lights,
        );
        let shadow_ubo = pack_shadow_ubo(
            &self.shadow_view_proj,
            model,
            [0.0, 0.0, 1.0, 1.0],
            2,
            0.5,
            1.0,
            0.0,
            0,
        );
        (ubo, shadow_ubo)
    }
}

fn write_f32_slice(dst: &mut [u8], offset: &mut usize, floats: &[f32]) {
    for &f in floats {
        dst[*offset..*offset + 4].copy_from_slice(&f.to_le_bytes());
        *offset += 4;
    }
}

#[allow(clippy::too_many_arguments)]
fn pack_shadow_ubo(
    light_vp: &Matrix,
    model: &Matrix,
    base_uv_xform: [f32; 4],
    alpha_mode: u8,
    alpha_cutoff: f32,
    base_alpha: f32,
    base_uv_rot: f32,
    base_tex_coord: u32,
) -> [u8; SCENE3D_SHADOW_UBO_BYTE_SIZE] {
    let mut out = [0u8; SCENE3D_SHADOW_UBO_BYTE_SIZE];
    let mut off = 0usize;
    write_f32_slice(&mut out, &mut off, light_vp);
    write_f32_slice(&mut out, &mut off, model);
    write_f32_slice(&mut out, &mut off, &base_uv_xform);
    write_f32_slice(
        &mut out,
        &mut off,
        &[alpha_mode as f32, alpha_cutoff, base_alpha, base_uv_rot],
    );
    write_f32_slice(&mut out, &mut off, &[base_tex_coord as f32, 0.0, 0.0, 0.0]);
    debug_assert_eq!(off, SCENE3D_SHADOW_UBO_BYTE_SIZE);
    out
}

#[allow(clippy::too_many_arguments)]
fn pack_scene3d_ubo(
    view_proj: &Matrix,
    model: &Matrix,
    shadow_view_proj: &Matrix,
    camera_pos: [f32; 3],
    exposure: f32,
    frame: [f32; 4],
    base_color: [f32; 4],
    emissive_mr: [f32; 4],
    surface: [f32; 4],
    key_color: [f32; 4],
    fill_color: [f32; 4],
    rim_color: [f32; 4],
    uv_xforms: [[f32; 4]; 5],
    uv_rotations: [f32; 4],
    pbr_extra: [f32; 4],
    uv_sets: [f32; 4],
    shadow_params: [f32; 4],
    lights: &[[f32; 16]; 4],
) -> [u8; SCENE3D_UBO_BYTE_SIZE] {
    let mut out = [0u8; SCENE3D_UBO_BYTE_SIZE];
    let mut off = 0usize;
    write_f32_slice(&mut out, &mut off, view_proj);
    write_f32_slice(&mut out, &mut off, model);
    write_f32_slice(&mut out, &mut off, shadow_view_proj);
    write_f32_slice(
        &mut out,
        &mut off,
        &[camera_pos[0], camera_pos[1], camera_pos[2], exposure],
    );
    write_f32_slice(&mut out, &mut off, &frame);
    write_f32_slice(&mut out, &mut off, &base_color);
    write_f32_slice(&mut out, &mut off, &emissive_mr);
    write_f32_slice(&mut out, &mut off, &surface);
    write_f32_slice(&mut out, &mut off, &key_color);
    write_f32_slice(&mut out, &mut off, &fill_color);
    write_f32_slice(&mut out, &mut off, &rim_color);
    for uvx in &uv_xforms {
        write_f32_slice(&mut out, &mut off, uvx);
    }
    write_f32_slice(&mut out, &mut off, &uv_rotations);
    write_f32_slice(&mut out, &mut off, &pbr_extra);
    write_f32_slice(&mut out, &mut off, &uv_sets);
    write_f32_slice(&mut out, &mut off, &shadow_params);
    for l in lights {
        write_f32_slice(&mut out, &mut off, l);
    }
    debug_assert_eq!(off, SCENE3D_UBO_BYTE_SIZE);
    out
}

#[cfg(feature = "scripting-luau")]
pub(crate) fn color_int_to_rgba_f32(c: ColorInt) -> [f32; 4] {
    let a = ((c >> 24) & 0xFF) as f32 / 255.0;
    let r = ((c >> 16) & 0xFF) as f32 / 255.0;
    let g = ((c >> 8) & 0xFF) as f32 / 255.0;
    let b = (c & 0xFF) as f32 / 255.0;
    [r, g, b, a]
}

#[cfg(feature = "scripting-luau")]
#[inline]
pub(crate) fn srgb_to_linear_channel(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

#[cfg(feature = "scripting-luau")]
pub(crate) fn color_int_to_linear_rgba(c: ColorInt) -> [f32; 4] {
    let rgba = color_int_to_rgba_f32(c);
    [
        srgb_to_linear_channel(rgba[0]),
        srgb_to_linear_channel(rgba[1]),
        srgb_to_linear_channel(rgba[2]),
        rgba[3],
    ]
}

#[cfg(feature = "scripting-luau")]
pub(crate) fn color_int_to_linear_rgb(c: ColorInt) -> [f32; 3] {
    let rgba = color_int_to_linear_rgba(c);
    [rgba[0], rgba[1], rgba[2]]
}

#[cfg(all(test, feature = "scripting-luau"))]
mod tests {
    use super::*;
    use crate::nxcb::NxcbBuilder;
    use crate::player::{
        EngineDriver, EngineDriverRound, EngineFile, EnginePlayerEvent, EnginePointerEvent,
        EngineStepInput, EngineWriter,
    };
    use crate::scene::{Scene, TYPE_LAYOUT_COMPONENT};
    use crate::script::{
        PROP_COMPONENT_NAME, PROP_CUSTOM_NUMBER_VALUE, TYPE_SCRIPT_INPUT_NUMBER,
        TYPE_SCRIPTED_DRAWABLE,
    };
    use nux_kernels::css_layout::keys as css_keys;

    fn compile_luau(source: &str) -> Vec<u8> {
        use nux_luau_ast::records::parse_options::ParseOptions;
        use nux_luau_bytecode::records::bytecode_encoder::BytecodeEncoder;
        use nux_luau_compiler::functions::compile::compile_bytes;
        use nux_luau_compiler::records::compile_options::CompileOptions;

        struct NoopEncoder;
        impl BytecodeEncoder for NoopEncoder {
            fn encode(&mut self, _data: &mut [u32]) {}
        }

        nux_luau_common::set_all_flags(true);
        let mut encoder = NoopEncoder;
        let bytes = compile_bytes(
            source.as_bytes(),
            &CompileOptions::default(),
            &ParseOptions::default(),
            &mut encoder as *mut dyn BytecodeEncoder,
        );
        assert!(
            bytes.first().copied().is_some_and(|version| version != 0),
            "Scene3D test Luau compilation failed: {}",
            String::from_utf8_lossy(bytes.get(1..).unwrap_or(&[]))
        );
        bytes
    }

    fn build_scene3d_box_batch(script_asset_id: u32, with_number_input: bool) -> Vec<u8> {
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
        b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
        b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
        b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 400.0);
        b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
        b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 400.0);
        b.create(3, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
        b.set_unsigned(
            ObjectRef::Id(3),
            PROP_SCENE3D_SCRIPT_ASSET_ID,
            script_asset_id,
        );
        if with_number_input {
            b.create(4, TYPE_SCRIPT_INPUT_NUMBER, Some(ObjectRef::Id(3)), None);
            b.set_text(ObjectRef::Id(4), PROP_COMPONENT_NAME, "level");
            b.set_number(ObjectRef::Id(4), PROP_CUSTOM_NUMBER_VALUE, 1.0);
        }
        b.finish()
    }

    #[test]
    fn update_only_configurator_has_zero_idle_cost_and_wakes_on_input_change() {
        let luau = r#"
            return function(scene)
                local box = scene:spawn(Mesh3D.box(1, 1, 1), { tag = "hero" })
                local updates = 0
                return {
                    update = function(self)
                        updates += 1
                        box:setPosition(vector.create(self.level or 0, 0, 0))
                        scene:emit("updated", updates)
                    end,
                }
            end
        "#;
        let mut scene = Scene::with_size(400.0, 400.0);
        scene.register_script_bytecode(1, "config.luau", compile_luau(luau));
        let batch = build_scene3d_box_batch(1, true);
        scene.apply_command_buffer(&batch).expect("apply batch");

        let step0 = scene.step(1.0 / 60.0);
        assert!(
            !step0.owes_time,
            "update-only configurator must have 0% idle cost (owes_time=false)"
        );
        assert_eq!(step0.script_events.len(), 1);
        assert_eq!(step0.script_events[0].name, "updated");
        assert_eq!(
            step0.script_events[0].payload,
            ScriptEventPayload::Number(1.0)
        );

        // Next idle frame: zero Luau calls, zero events, owes_time remains false.
        let step1 = scene.step(1.0 / 60.0);
        assert!(!step1.owes_time);
        assert!(step1.script_events.is_empty());

        // Mutate the bound `level` input (CommandId 4 in build_scene3d_box_batch).
        let mut upd = NxcbBuilder::new();
        upd.set_number(ObjectRef::Id(4), PROP_CUSTOM_NUMBER_VALUE, 5.0);
        scene
            .apply_command_buffer(&upd.finish())
            .expect("update input");
        let step2 = scene.step(1.0 / 60.0);
        assert!(!step2.owes_time);
        assert_eq!(step2.script_events.len(), 1);
        assert_eq!(
            step2.script_events[0].payload,
            ScriptEventPayload::Number(2.0)
        );
        let entry = scene.scene3d.entry(Scene3dId(0)).expect("entry");
        let w = entry.world.borrow();
        assert_eq!(w.local_pos[0], [5.0, 0.0, 0.0]);
    }

    #[test]
    fn interactive_tap_raycast_world_to_screen_consume_and_driver_delivery() {
        let luau = r#"
            return function(scene)
                scene.camera:perspective(45, 0.1, 100)
                scene.camera:setPosition(vector.create(0, 0, 5))
                scene.camera:lookAt(vector.create(0, 0, 0))
                local target = scene:spawn(Mesh3D.box(2, 2, 2), {
                    position = vector.create(0, 0, 0),
                    tag = "target",
                })
                local sfx = scene:audio("sfx/hit.wav")
                return {
                    pointerDown = function(self, ev)
                        ev:consume()
                        local ray = scene.camera:screenToRay(ev.x, ev.y)
                        local hit = scene:raycast(ray.origin, ray.dir, 50)
                        if hit.hit and hit.entity == target and hit.tag == "target" then
                            local screen = scene.camera:worldToScreen(hit.point)
                            if screen.visible then
                                sfx:play({ volume = 0.8 })
                                scene:emit("scored", 10)
                            end
                        end
                    end,
                }
            end
        "#;

        struct CaptureDriver {
            seen: Rc<RefCell<Vec<(String, ScriptEventPayload)>>>,
        }
        impl EngineDriver for CaptureDriver {
            fn drive(
                &mut self,
                round: EngineDriverRound<'_>,
                _writer: &mut EngineWriter<'_>,
            ) -> Result<(), String> {
                for ev in round.events {
                    if let EnginePlayerEvent::ScriptEvent(se) = ev {
                        self.seen
                            .borrow_mut()
                            .push((se.name.clone(), se.payload.clone()));
                    }
                }
                Ok(())
            }
        }

        let mut file = EngineFile::new_empty(400.0, 400.0).expect("new_empty");
        let (aid, _) = file.register_script("game.luau", compile_luau(luau));
        let mut player = file.instantiate(0).expect("instantiate");
        let batch = build_scene3d_box_batch(aid, false);
        player.apply_command_buffer(&batch).expect("apply batch");
        let seen = Rc::new(RefCell::new(Vec::new()));
        player.set_driver(Some(Box::new(CaptureDriver {
            seen: Rc::clone(&seen),
        })));

        // Initial layout settle so scene.width == 400, scene.height == 400.
        let init_out = player.step(&EngineStepInput::default()).expect("init step");
        assert!(!init_out.owes_time);

        // Tap center (200, 200) -> hits target box at origin!
        let tap_out = player
            .step(&EngineStepInput {
                dt: 1.0 / 60.0,
                pointer_events: vec![EnginePointerEvent::Down {
                    x: 200.0,
                    y: 200.0,
                    pointer_id: 1,
                }],
                ..EngineStepInput::default()
            })
            .expect("tap step");

        assert!(
            tap_out.pointer_hit,
            "tap on <scene3d> must report pointer_hit"
        );
        assert!(
            tap_out.taken_pointer,
            "ev:consume() on <scene3d> must report taken_pointer"
        );
        assert_eq!(tap_out.script_events.len(), 1);
        assert_eq!(tap_out.script_events[0].name, "scored");
        assert_eq!(
            tap_out.script_events[0].payload,
            ScriptEventPayload::Number(10.0)
        );
        assert_eq!(tap_out.audio_commands.len(), 1);
        assert_eq!(tap_out.audio_commands[0].path, "sfx/hit.wav");
        assert_eq!(
            seen.borrow().as_slice(),
            &[("scored".to_owned(), ScriptEventPayload::Number(10.0))]
        );
    }

    #[test]
    fn hostile_luau_caps_cycles_stale_handles_nan_and_step_budget_are_panic_free() {
        // 1. Entity cap, light cap, instance cap, parent cycle, stale handle, NaN rejection.
        let luau = r#"
            return function(scene)
                local mesh = Mesh3D.box(1, 1, 1)
                local a = scene:spawn(mesh, { tag = "a" })
                local b = scene:spawn(mesh, { tag = "b", parent = a })
                -- Hierarchy cycle must error cleanly under pcall
                local ok_cycle = pcall(function() a:setParent(b) end)
                assert(not ok_cycle, "expected parent cycle error")

                -- Destroy + stale handle must be safe no-op
                b:destroy()
                assert(not b:alive())
                b:setPosition(vector.create(1, 2, 3))

                -- NaN must not poison transforms
                a:setPosition(vector.create(0/0, 1, 2))
                assert(a:position().x == 0, "NaN position must be rejected")

                -- Dynamic light cap (max 4)
                for i = 1, 4 do
                    scene:addLight({ kind = "point", position = vector.create(i, 2, 0) })
                end
                local ok_light5 = pcall(function()
                    scene:addLight({ kind = "point" })
                end)
                assert(not ok_light5, "5th light must fail cleanly")

                -- Instance batch cap (max 16384)
                local batch = scene:spawnBatch(mesh, 100)
                batch:setCount(2)
                batch:setTransform(0, vector.create(1, 2, 3), Quat.fromEuler(0, 1, 0), 2)
                batch:setColor(0, Color.rgb(255, 0, 128))
                batch:setCustom(0, 1, 2, 3, 4)
                local ok_oob = pcall(function()
                    batch:setTransform(100, vector.create(0, 0, 0))
                end)
                assert(not ok_oob, "OOB instance index must fail cleanly")
                local ok_big_batch = pcall(function()
                    scene:spawnBatch(mesh, 16385)
                end)
                assert(not ok_big_batch, "over-cap instance batch must fail cleanly")

                -- Entity cap (max 1024 total alive; 1 already alive)
                for i = 2, 1024 do
                    scene:spawn(mesh)
                end
                local ok_1025 = pcall(function() scene:spawn(mesh) end)
                assert(not ok_1025, "1025th entity must fail cleanly")

                scene:emit("verified", true)
                return {}
            end
        "#;
        let mut scene = Scene::with_size(300.0, 300.0);
        scene.register_script_bytecode(1, "caps.luau", compile_luau(luau));
        scene
            .apply_command_buffer(&build_scene3d_box_batch(1, false))
            .expect("apply");
        let rep = scene.step(0.016);
        let entry = scene.scene3d.entry(Scene3dId(0)).expect("entry");
        assert!(
            entry.last_error.is_none(),
            "unexpected error: {:?}",
            entry.last_error
        );
        assert_eq!(rep.script_events.len(), 1);
        assert_eq!(rep.script_events[0].name, "verified");
        assert_eq!(rep.script_events[0].payload, ScriptEventPayload::Bool(true));

        // 2. Infinite loop hits step budget cleanly without hanging.
        let hang_luau = r#"
            return function(scene)
                return {
                    advance = function(self, dt)
                        while true do end
                    end,
                }
            end
        "#;
        let mut hang_scene = Scene::with_size(200.0, 200.0);
        hang_scene.scene3d.set_step_budget(5_000);
        hang_scene.register_script_bytecode(2, "hang.luau", compile_luau(hang_luau));
        hang_scene
            .apply_command_buffer(&build_scene3d_box_batch(2, false))
            .expect("apply");
        let _ = hang_scene.step(0.016);
        let hang_entry = hang_scene.scene3d.entry(Scene3dId(0)).expect("entry");
        assert_eq!(hang_entry.last_error, Some(ScriptError::BudgetExceeded));
    }

    #[test]
    fn procedural_mesh_from_data_update_positions_buffer_batch_and_overlaps() {
        let luau = r#"
            return function(scene)
                local tri = Mesh3D.fromData({
                    positions = {
                        vector.create(-1, 0, 0),
                        vector.create(1, 0, 0),
                        vector.create(0, 2, 0),
                    },
                    indices = { 0, 1, 2 },
                    dynamic = true,
                })
                assert(tri:vertexCount() == 3)
                assert(tri:triangleCount() == 1)
                tri:updatePositions({
                    vector.create(-2, 0, 0),
                    vector.create(2, 0, 0),
                    vector.create(0, 3, 0),
                }, true)
                local e = scene:spawn(tri, { tag = "tri", collider = "mesh" })
                local hits = scene:overlapSphere(vector.create(0, 1, 0), 1.5)
                assert(#hits == 1 and hits[1] == e)
                local aabb_hits = scene:overlapAabb(vector.create(-1, -1, -1), vector.create(1, 1, 1))
                assert(#aabb_hits == 1 and aabb_hits[1] == e)

                -- Zero-loop Luau buffer bulk write into InstanceBatch3D (80 bytes per instance)
                local batch = scene:spawnBatch(tri, 2)
                local buf = buffer.create(160)
                buffer.writef32(buf, 0, 1.0)
                buffer.writef32(buf, 20, 1.0)
                buffer.writef32(buf, 40, 1.0)
                buffer.writef32(buf, 48, 1.0)
                buffer.writef32(buf, 60, 1.0)
                batch:writeBuffer(buf, 2)
                assert(batch:count() == 2)

                -- Quat * vector and Mat4 * vector
                local q = Quat.fromAxisAngle(vector.create(0, 1, 0), math.pi / 2)
                local rv = q * vector.create(1, 0, 0)
                assert(math.abs(rv.z + 1.0) < 1e-4)
                scene:emit("ok", "passed")
                return {}
            end
        "#;
        let mut scene = Scene::with_size(300.0, 300.0);
        scene.register_script_bytecode(1, "proc.luau", compile_luau(luau));
        scene
            .apply_command_buffer(&build_scene3d_box_batch(1, false))
            .expect("apply");
        let rep = scene.step(0.016);
        let entry = scene.scene3d.entry(Scene3dId(0)).expect("entry");
        assert!(
            entry.last_error.is_none(),
            "unexpected error: {:?}",
            entry.last_error
        );
        assert_eq!(rep.script_events.len(), 1);
        assert_eq!(
            rep.script_events[0].payload,
            ScriptEventPayload::String("passed".to_owned())
        );
    }

    #[test]
    fn scene3d_participates_in_transform_tree_and_property_readback() {
        use crate::scene::{DriverPropertyKind, OwnedPropertyValue, PROP_NODE_X, PROP_OPACITY};

        let luau = r#"
            return function(scene)
                scene:spawn(Mesh3D.box(1, 1, 1))
                return {}
            end
        "#;
        let mut scene = Scene::with_size(400.0, 400.0);
        scene.register_script_bytecode(1, "xform.luau", compile_luau(luau));
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
        b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
        b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
        b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0);
        b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
        b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0);
        b.create(3, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
        b.set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
        b.set_number(ObjectRef::Id(3), PROP_NODE_X, 150.0);
        b.set_number(ObjectRef::Id(3), PROP_OPACITY, 0.3);
        b.set_number(ObjectRef::Id(3), PROP_SCENE3D_EXPOSURE, 2.0);
        b.set_bool(ObjectRef::Id(3), PROP_SCENE3D_PAUSED, true);
        b.set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SHADOW_MODE, 1);
        scene.apply_command_buffer(&b.finish()).expect("apply");
        let _ = scene.step(0.016);

        let entry = scene.scene3d.entry(Scene3dId(0)).expect("scene3d");
        let node = entry.node;
        let world = scene.transforms.world(node);
        assert!(
            (world.tx() - 150.0).abs() < 1e-3,
            "Scene3d world tx must propagate: got {}",
            world.tx()
        );
        assert!(
            (scene.transforms.render_opacity(node) - 0.3).abs() < 1e-4,
            "Scene3d render_opacity must propagate: got {}",
            scene.transforms.render_opacity(node)
        );
        assert_eq!(
            scene.read_property(node.0, PROP_SCENE3D_EXPOSURE, DriverPropertyKind::Number),
            Some(OwnedPropertyValue::Number(2.0))
        );
        assert_eq!(
            scene.read_property(node.0, PROP_SCENE3D_PAUSED, DriverPropertyKind::Bool),
            Some(OwnedPropertyValue::Bool(true))
        );
        assert_eq!(
            scene.read_property(
                node.0,
                PROP_SCENE3D_SHADOW_MODE,
                DriverPropertyKind::Unsigned
            ),
            Some(OwnedPropertyValue::Unsigned(1))
        );
    }

    #[test]
    fn procedural_mesh_gpu_ids_are_unique_across_scene3d_worlds() {
        let luau = r#"
            return function(scene)
                local m = Mesh3D.box(1, 1, 1)
                scene:spawn(m)
                return {}
            end
        "#;
        let mut scene = Scene::with_size(400.0, 400.0);
        scene.register_script_bytecode(1, "mesh.luau", compile_luau(luau));
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
        b.create(2, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
        b.set_unsigned(ObjectRef::Id(2), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
        b.create(3, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
        b.create(4, TYPE_SCENE3D, Some(ObjectRef::Id(3)), None);
        b.set_unsigned(ObjectRef::Id(4), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
        scene.apply_command_buffer(&b.finish()).expect("apply");
        let _ = scene.step(0.016);

        let id0 = scene
            .scene3d
            .entry(Scene3dId(0))
            .unwrap()
            .world
            .borrow()
            .meshes[0]
            .gpu_mesh_id;
        let id1 = scene
            .scene3d
            .entry(Scene3dId(1))
            .unwrap()
            .world
            .borrow()
            .meshes[0]
            .gpu_mesh_id;
        assert_ne!(
            id0, id1,
            "procedural GPU mesh IDs must be unique across Scene3d worlds"
        );
    }

    #[test]
    fn narrow_phase_mesh_and_obb_raycast_misses_never_fall_back_to_aabb() {
        let luau = r#"
            return function(scene)
                -- Single right triangle in lower-left half of [-1, 1] x [-1, 1] at z=0.
                local tri = Mesh3D.fromData({
                    positions = {
                        vector.create(-1, -1, 0),
                        vector.create( 1, -1, 0),
                        vector.create(-1,  1, 0),
                    },
                    indices = { 0, 1, 2 },
                })
                scene:spawn(tri, { collider = "mesh", tag = "tri" })

                -- Ray through the empty upper-right quadrant (0.7, 0.7) inside world AABB:
                -- narrow-phase triangle test runs and misses -> MUST report hit=false!
                local miss_tri = scene:raycast(vector.create(0.7, 0.7, 5), vector.create(0, 0, -1), 20)
                assert(not miss_tri.hit, "mesh raycast miss must not fall back to AABB")

                -- Ray through the actual triangle (-0.5, -0.5): MUST hit!
                local hit_tri = scene:raycast(vector.create(-0.5, -0.5, 5), vector.create(0, 0, -1), 20)
                assert(hit_tri.hit and hit_tri.tag == "tri", "mesh raycast must hit triangle")

                -- Rotated thin box at x=10: world AABB covers empty corners around the OBB.
                local bar = scene:spawn(Mesh3D.box(4, 0.4, 1), {
                    position = vector.create(10, 0, 0),
                    rotation = Quat.fromEuler(0, 0, math.pi / 4),
                    collider = "aabb",
                    tag = "bar",
                })
                local miss_obb = scene:raycast(vector.create(11.3, -1.3, 5), vector.create(0, 0, -1), 20)
                assert(not miss_obb.hit, "OBB miss must not fall back to world AABB")
                local hit_obb = scene:raycast(vector.create(10, 0, 5), vector.create(0, 0, -1), 20)
                assert(hit_obb.hit and hit_obb.entity == bar, "OBB center ray must hit")

                scene:emit("ray_ok", true)
                return {}
            end
        "#;
        let mut scene = Scene::with_size(300.0, 300.0);
        scene.register_script_bytecode(1, "ray.luau", compile_luau(luau));
        scene
            .apply_command_buffer(&build_scene3d_box_batch(1, false))
            .expect("apply");
        let rep = scene.step(0.016);
        let entry = scene.scene3d.entry(Scene3dId(0)).expect("entry");
        assert!(
            entry.last_error.is_none(),
            "unexpected error: {:?}",
            entry.last_error
        );
        assert_eq!(rep.script_events.len(), 1);
        assert_eq!(rep.script_events[0].name, "ray_ok");
    }

    #[test]
    fn non_scene3d_3d_inputs_refused_and_initial_update_error_and_init_fail_handled() {
        // 1. ScriptInputModel3d under a regular ScriptedDrawable must be refused at Create.
        let mut scene = Scene::with_size(300.0, 300.0);
        let mut bad = NxcbBuilder::new();
        bad.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
        bad.create(2, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None);
        bad.create(
            3,
            crate::script::TYPE_SCRIPT_INPUT_MODEL3D,
            Some(ObjectRef::Id(2)),
            None,
        );
        assert!(
            scene.apply_command_buffer(&bad.finish()).is_err(),
            "3D model input under non-Scene3d parent must be rejected"
        );

        // 2. Initial update() error must be recorded and stop advance scheduling.
        let throw_update = r#"
            return function(scene)
                return {
                    update = function(self)
                        error("initial update boom")
                    end,
                    advance = function(self, dt)
                        return true
                    end,
                }
            end
        "#;
        let mut scene2 = Scene::with_size(300.0, 300.0);
        scene2.register_script_bytecode(1, "throw_upd.luau", compile_luau(throw_update));
        scene2
            .apply_command_buffer(&build_scene3d_box_batch(1, false))
            .expect("apply");
        let entry = scene2.scene3d.entry(Scene3dId(0)).expect("entry");
        assert!(
            entry.last_error.is_some(),
            "initial update error must be preserved on entry.last_error"
        );
        assert!(
            !entry.advance_wants_time,
            "initial update error must disable advance_wants_time"
        );

        // 3. Init failure must not retry on unrelated NXCB batches.
        let throw_init = r#"
            return function(scene)
                error("init boom")
            end
        "#;
        let mut scene3 = Scene::with_size(300.0, 300.0);
        scene3.register_script_bytecode(1, "throw_init.luau", compile_luau(throw_init));
        scene3
            .apply_command_buffer(&build_scene3d_box_batch(1, false))
            .expect("apply");
        assert!(scene3.scene3d.entry(Scene3dId(0)).unwrap().init_failed);
        let mut unrelated = NxcbBuilder::new();
        unrelated.create(10, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
        scene3
            .apply_command_buffer(&unrelated.finish())
            .expect("unrelated batch");
        assert!(scene3.scene3d.entry(Scene3dId(0)).unwrap().init_failed);
    }

    #[test]
    fn notify_reduced_motion_rewakes_advance_and_callback_names_protected() {
        let luau = r#"
            return function(scene)
                local ticks = 0
                return {
                    advance = function(self, dt)
                        if scene.reducedMotion then
                            return false
                        end
                        ticks += 1
                        scene:emit("tick", ticks)
                        return true
                    end,
                }
            end
        "#;
        let mut scene = Scene::with_size(300.0, 300.0);
        scene.register_script_bytecode(1, "rm.luau", compile_luau(luau));
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
        b.create(2, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
        b.set_unsigned(ObjectRef::Id(2), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
        // Attempt to bind an input named "advance" — must NOT overwrite the advance callback!
        b.create(3, TYPE_SCRIPT_INPUT_NUMBER, Some(ObjectRef::Id(2)), None);
        b.set_text(ObjectRef::Id(3), PROP_COMPONENT_NAME, "advance");
        b.set_number(ObjectRef::Id(3), PROP_CUSTOM_NUMBER_VALUE, 99.0);
        scene.apply_command_buffer(&b.finish()).expect("apply");

        let s1 = scene.step(0.016);
        assert!(
            s1.owes_time,
            "advance callback must survive input named 'advance'"
        );
        assert_eq!(s1.script_events.len(), 1);

        // Enable reduced motion -> advance returns false -> idle.
        scene.set_reduce_motion(true);
        let s2 = scene.step(0.016);
        assert!(
            !s2.owes_time,
            "Notify controller returning false must go idle"
        );

        // Disable reduced motion -> Notify policy must wake advance again!
        scene.set_reduce_motion(false);
        let s3 = scene.step(0.016);
        assert!(
            s3.owes_time,
            "disabling reduced motion must re-wake Notify-mode Scene3d controller"
        );
        assert_eq!(s3.script_events.len(), 1);
    }

    #[test]
    fn multitouch_captures_and_noncaptured_move_up_and_validate_module() {
        let luau = r#"
            local UP = vector.create(0, 1, 0)
            local _q = Quat.fromAxisAngle(UP, 0.5)
            return function(scene)
                return {
                    pointerDown = function(self, ev)
                        if ev.x < 100 then
                            return true
                        end
                        return false
                    end,
                    pointerMove = function(self, ev)
                        scene:emit("move", ev.id)
                    end,
                    pointerUp = function(self, ev)
                        scene:emit("up", ev.id)
                    end,
                }
            end
        "#;
        let bytecode = compile_luau(luau);
        assert!(
            Scene3dTable::validate_scene3d_module("touch.luau", &bytecode),
            "Scene3d module using Vec3/Quat at module scope must validate"
        );
        let broken_canvas = compile_luau(r#"error("module boom")"#);
        assert!(
            !Scene3dTable::validate_scene3d_module("broken.luau", &broken_canvas),
            "broken canvas module throwing at module scope must NOT validate as Scene3d"
        );

        let mut scene = Scene::with_size(400.0, 400.0);
        scene.register_script_bytecode(1, "touch.luau", bytecode);
        scene
            .apply_command_buffer(&build_scene3d_box_batch(1, false))
            .expect("apply");
        let _ = scene.step(0.016);

        // Finger 1 consumes at x=50; Finger 2 also consumes at x=60 -> BOTH stay captured!
        assert!(
            scene
                .pointer_down_with_id(50.0, 50.0, 1)
                .script_captured
                .is_some()
        );
        assert!(
            scene
                .pointer_down_with_id(60.0, 50.0, 2)
                .script_captured
                .is_some()
        );
        assert!(scene.scene3d.is_captured_pointer(1));
        assert!(scene.scene3d.is_captured_pointer(2));
        let _ = scene.pointer_up_with_id(50.0, 50.0, 1);
        assert!(!scene.scene3d.is_captured_pointer(1));
        assert!(
            scene.scene3d.is_captured_pointer(2),
            "releasing finger 1 must preserve finger 2 capture"
        );
        let _ = scene.pointer_up_with_id(60.0, 50.0, 2);
        let _ = scene.step(0.016);

        // Finger 3 does NOT consume pointerDown (x=250 >= 100), yet non-captured Move & Up
        // must still reach the controller!
        assert!(
            scene
                .pointer_down_with_id(250.0, 50.0, 3)
                .script_captured
                .is_none()
        );
        let _ = scene.pointer_move_with_id(255.0, 55.0, 0.016, 3);
        let _ = scene.pointer_up_with_id(255.0, 55.0, 3);
        let rep = scene.step(0.016);
        let names: Vec<&str> = rep.script_events.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["move", "up"],
            "non-captured move and up must be delivered to Scene3d controller"
        );
    }

    #[test]
    fn unconsumed_pointer_invalidates_revision_and_captured_up_releases_shaders() {
        let luau = r#"
            return function(scene)
                local e = scene:spawn(Mesh3D.box(1, 1, 1))
                return {
                    pointerMove = function(self, ev)
                        e:setPosition(ev.x * 0.01, 0, 0)
                        return false
                    end,
                    pointerWheel = function(self, ev)
                        e:setPosition(0, ev.dy * 0.01, 0)
                        return false
                    end,
                }
            end
        "#;
        let mut scene = Scene::with_size(400.0, 400.0);
        scene.register_script_bytecode(1, "hover.luau", compile_luau(luau));
        scene
            .apply_command_buffer(&build_scene3d_box_batch(1, false))
            .expect("apply");
        let _ = scene.step(0.016);
        assert!(
            scene
                .scene3d
                .entry(Scene3dId(0))
                .unwrap()
                .last_error
                .is_none(),
            "controller should initialize cleanly"
        );

        let rev0 = scene.revision();
        let move_out = scene.pointer_move_with_id(100.0, 100.0, 0.016, 1);
        assert!(move_out.script_captured.is_none());
        assert!(
            scene.revision() > rev0,
            "unconsumed pointerMove mutating static Scene3d must bump scene revision"
        );

        let rev1 = scene.revision();
        let consumed_wheel = scene.scroll_wheel(100.0, 100.0, 0.0, 12.0);
        assert!(!consumed_wheel);
        assert!(
            scene.revision() > rev1,
            "unconsumed pointerWheel mutating static Scene3d must bump scene revision"
        );
    }

    #[test]
    fn video_input_autoplays_and_triggers_and_renames_and_envelopes_and_sphere_raycast() {
        // 1. SignedContent envelope decoding (unsigned v3, signed 64-byte sig, raw).
        let raw_bc = compile_luau(
            r#"
            return function(scene)
                local count = 0
                local box = scene:spawn(Mesh3D.box(2, 2, 2))
                box:setCollider("sphere")
                box:setTag("ball")
                return {
                    update = function(self)
                        if self.stale ~= nil then
                            scene:emit("stale_present", true)
                        else
                            scene:emit("stale_cleared", true)
                        end
                    end,
                    init = function(self)
                        count += 1
                        scene:emit("init_called", count)
                    end,
                    advance = function(self, dt)
                        return false
                    end,
                }
            end
        "#,
        );
        let mut unsigned_v3 = vec![0x03u8];
        unsigned_v3.extend_from_slice(&raw_bc);
        let mut signed_v1 = vec![0x81u8];
        signed_v1.extend(std::iter::repeat_n(0xABu8, 64));
        signed_v1.extend_from_slice(&raw_bc);
        assert!(Scene3dTable::validate_scene3d_enveloped_module(
            "env_v3.luau",
            &unsigned_v3
        ));
        assert!(Scene3dTable::validate_scene3d_enveloped_module(
            "env_signed.luau",
            &signed_v1
        ));
        assert!(!Scene3dTable::validate_scene3d_enveloped_module(
            "env_trunc.luau",
            &[0x80, 0x01, 0x02]
        ));

        // 2. Register signed envelope + hidden video input + reserved trigger "init" + rename input.
        let mut scene = Scene::with_size(400.0, 400.0);
        scene.register_named_video_asset(
            "clip.mp4".to_owned(),
            crate::video::VideoAssetEntry {
                asset_id: 99,
                source_key: "clip.mp4".to_owned(),
                content_type: "video/mp4".to_owned(),
                duration: 2.0,
                width: 64.0,
                height: 64.0,
                encoded_bytes: None,
            },
        );
        scene.register_script_bytecode(1, "env_signed.luau", signed_v1);
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
        b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
        b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
        b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 400.0);
        b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
        b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 400.0);
        b.create(3, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
        b.set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
        // Video input slot.
        b.create(
            4,
            crate::script::TYPE_SCRIPT_INPUT_VIDEO,
            Some(ObjectRef::Id(3)),
            None,
        );
        b.set_text(ObjectRef::Id(4), PROP_COMPONENT_NAME, "backdrop");
        b.set_asset(
            ObjectRef::Id(4),
            crate::script::PROP_SCRIPT_INPUT_VIDEO_ASSET_ID,
            "clip.mp4",
        );
        // Trigger named "init" (must be blocked by RESERVED_CALLBACK_NAMES!).
        b.create(
            5,
            crate::script::TYPE_SCRIPT_INPUT_TRIGGER,
            Some(ObjectRef::Id(3)),
            None,
        );
        b.set_text(ObjectRef::Id(5), PROP_COMPONENT_NAME, "init");
        b.set_unsigned(ObjectRef::Id(5), PROP_CUSTOM_TRIGGER_VALUE, 1);
        // Number input named "stale", later renamed to "".
        b.create(6, TYPE_SCRIPT_INPUT_NUMBER, Some(ObjectRef::Id(3)), None);
        b.set_text(ObjectRef::Id(6), PROP_COMPONENT_NAME, "stale");
        b.set_number(ObjectRef::Id(6), PROP_CUSTOM_NUMBER_VALUE, 7.0);
        scene.apply_command_buffer(&b.finish()).expect("apply");
        let rep0 = scene.step(0.016);
        assert!(
            rep0.script_events.iter().any(|e| e.name == "stale_present"),
            "initial update should see stale input"
        );
        // Video input must want playback immediately!
        let vis = scene.visible_videos(nux_kernels::math::aabb::Aabb::new(0.0, 0.0, 400.0, 400.0));
        assert!(
            vis.iter().any(|info| {
                info.source_key == "clip.mp4"
                    && scene
                        .videos
                        .video(info.video_id)
                        .is_some_and(|v| v.wants_play())
            }),
            "Scene3d video texture input must request playback: {vis:?}"
        );

        // Firing trigger named "init" must NOT invoke init lifecycle callback!
        let mut trig = NxcbBuilder::new();
        trig.set_unsigned(ObjectRef::Id(5), PROP_CUSTOM_TRIGGER_VALUE, 2);
        // Also rename input "stale" -> "" so old field is cleared on self.
        trig.set_text(ObjectRef::Id(6), PROP_COMPONENT_NAME, "");
        scene.apply_command_buffer(&trig.finish()).expect("rename");
        let rep1 = scene.step(0.016);
        assert!(
            !rep1.script_events.iter().any(|e| e.name == "init_called"),
            "trigger named 'init' must not re-invoke lifecycle callback"
        );
        assert!(
            rep1.script_events.iter().any(|e| e.name == "stale_cleared"),
            "renaming input to empty string must remove stale controller field"
        );

        // 3. Sphere raycast hits corner of circumsphere outside [-1, 1] AABB!
        let hits = scene
            .scene3d
            .entry(Scene3dId(0))
            .unwrap()
            .world
            .borrow_mut()
            .raycast_all([1.2, 0.0, 5.0], [0.0, 0.0, -1.0], 20.0, u32::MAX);
        assert_eq!(
            hits.len(),
            1,
            "sphere collider of radius sqrt(3) around [-1,1]^3 must hit ray at x=1.2"
        );
        assert_eq!(hits[0].tag.as_str(), "ball");

        // 4. `update_mesh_positions` refreshes `mesh.local_center`.
        {
            let mut w = scene
                .scene3d
                .entry(Scene3dId(0))
                .unwrap()
                .world
                .borrow_mut();
            let mh = Mesh3dHandle {
                slot: 0,
                generation: 1,
            };
            let count = w.meshes[0].mesh.vertices.len();
            let shifted: Vec<[f32; 3]> = w.meshes[0]
                .mesh
                .vertices
                .iter()
                .map(|v| [v.position[0] + 10.0, v.position[1] + 5.0, v.position[2]])
                .collect();
            assert_eq!(shifted.len(), count);
            w.update_mesh_positions(mh, &shifted, false)
                .expect("updatePositions");
            assert!((w.meshes[0].mesh.local_center[0] - 10.0).abs() < 1e-4);
            assert!((w.meshes[0].mesh.local_center[1] - 5.0).abs() < 1e-4);
        }

        // 5. `retire_scene3d` releases retained CPU meshes/batches.
        let world_rc = Rc::clone(&scene.scene3d.entry(Scene3dId(0)).unwrap().world);
        assert!(!world_rc.borrow().meshes.is_empty());
        scene.scene3d.retire_scene3d(Scene3dId(0));
        assert!(
            world_rc.borrow().meshes.is_empty(),
            "retire_scene3d must release retained CPU scene geometry"
        );
    }

    #[test]
    fn failed_initial_update_stays_stopped_after_resize_and_zero_time_scale_idles() {
        let throw_update = r#"
            return function(scene)
                return {
                    update = function(self)
                        error("initial update fail")
                    end,
                    advance = function(self, dt)
                        scene:emit("should_not_run", true)
                        return true
                    end,
                }
            end
        "#;
        let mut scene = Scene::with_size(300.0, 300.0);
        scene.register_script_bytecode(1, "fail_upd.luau", compile_luau(throw_update));
        scene
            .apply_command_buffer(&build_scene3d_box_batch(1, false))
            .expect("apply");
        assert!(scene.scene3d.entry(Scene3dId(0)).unwrap().init_failed);
        // Resizing from default 300x300 to 500x400 must NOT restart advance!
        scene.scene3d.notify_resize(Scene3dId(0), 500.0, 400.0);
        let rep = scene.step(0.016);
        assert!(
            rep.script_events.is_empty(),
            "resize must not restart advance after failed initial update"
        );
        assert!(
            !scene
                .scene3d
                .entry(Scene3dId(0))
                .unwrap()
                .advance_wants_time
        );

        // Zero time_scale must not schedule frozen time-dependent materials.
        let mat_luau = r#"
            return function(scene)
                return {}
            end
        "#;
        let mut s2 = Scene::with_size(300.0, 300.0);
        s2.register_script_bytecode(1, "static.luau", compile_luau(mat_luau));
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
        b.create(2, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
        b.set_unsigned(ObjectRef::Id(2), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
        b.set_number(ObjectRef::Id(2), PROP_SCENE3D_TIME_SCALE, 0.0);
        s2.apply_command_buffer(&b.finish()).expect("apply");
        {
            let e = s2.scene3d.entry(Scene3dId(0)).unwrap();
            let mut w = e.world.borrow_mut();
            w.materials.push(MaterialInstanceEntry {
                generation: 1,
                alive: true,
                shader_asset_id: 1,
                shader_ref: ScriptAssetRef::Name("time.wgsl".to_owned()),
                uniform_values: SharedStringMap::new(),
                ubo_bytes: Vec::new(),
                image_bindings: SharedU64Map::new(),
                video_bindings: SharedU64Map::new(),
                shader_flags: Material3dFlags::default(),
                alpha_mode_override: None,
                double_sided_override: None,
                uses_time: true,
                supports_instancing: false,
            });
        }
        assert!(
            !s2.scene3d.effective_owes_time(Scene3dId(0), &s2.tree),
            "timeScale=0 must not schedule frozen time-dependent materials"
        );
        let rep2 = s2.step(0.016);
        assert!(
            !rep2.owes_time,
            "step at timeScale=0 must not owe time for frozen materials"
        );
    }

    #[test]
    fn mixed_polarity_batch_splits_winding_and_respects_budget() {
        let mut data = Vec::new();
        let stride = SCENE3D_INSTANCE_STRIDE as usize;
        // Instance 0: positive scale (+1, +1, +1) at z = -2
        let m0 = model_math::trs([0.0, 0.0, -2.0], [0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0]);
        // Instance 1: reflected scale (-1, +1, +1) at z = -4
        let m1 = model_math::trs([0.0, 0.0, -4.0], [0.0, 0.0, 0.0, 1.0], [-1.0, 1.0, 1.0]);
        for m in [m0, m1] {
            let row_major: [f32; 20] = [
                m[0], m[4], m[8], m[12], m[1], m[5], m[9], m[13], m[2], m[6], m[10], m[14], 1.0,
                1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0,
            ];
            for f in row_major {
                data.extend_from_slice(&f.to_le_bytes());
            }
        }
        assert_eq!(data.len(), 2 * stride);
        let view = model_math::IDENTITY;
        let mut cache = BatchStreamCache::new(&data, 2, [0.0; 3], &view);
        let mut streams = Vec::new();
        let mut budget = 1024u64;
        let subs = cache.subdraws(&data, 0, false, &[], 16, &mut streams, &mut budget);
        assert_eq!(
            subs.len(),
            2,
            "mixed batch must split into 2 winding subdraws (for both single-sided and double-sided lighting)"
        );
        assert!(!subs[0].mirrored_flip);
        assert!(subs[1].mirrored_flip);
        assert_eq!(streams.len(), 2);
        // Second primitive of the same GLB must reuse the cached split streams without allocating!
        let budget_before = budget;
        let subs2 = cache.subdraws(&data, 0, false, &[], 16, &mut streams, &mut budget);
        assert_eq!(subs2.len(), 2);
        assert_eq!(
            streams.len(),
            2,
            "subsequent primitives must reuse cached batch streams"
        );
        assert_eq!(budget, budget_before);
    }

    #[test]
    fn round3_sphere_overlaps_zero_dt_reset_failed_update_clocks_and_image_revision() {
        let luau = r#"
            return function(scene)
                local e = scene:spawn(Mesh3D.box(2, 2, 2))
                e:setCollider("sphere")
                return {
                    advance = function(self, dt)
                        scene:emit("dt", scene.dt)
                        return true
                    end,
                }
            end
        "#;
        let mut scene = Scene::with_size(300.0, 300.0);
        scene.register_script_bytecode(1, "r3.luau", compile_luau(luau));
        scene
            .apply_command_buffer(&build_scene3d_box_batch(1, false))
            .expect("apply");

        // 1. Non-zero step sets scene.dt > 0, then zero-dt step MUST reset scene.dt == 0.0!
        let rep1 = scene.step(0.05);
        assert!(matches!(
            rep1.script_events.last().map(|e| &e.payload),
            Some(ScriptEventPayload::Number(n)) if (*n - 0.05).abs() < 1e-4
        ));
        let rep0 = scene.step(0.0);
        assert!(
            matches!(
                rep0.script_events.last().map(|e| &e.payload),
                Some(ScriptEventPayload::Number(n)) if n.abs() < 1e-6
            ),
            "scene.dt must reset to 0 on zero-duration advancement: {:?}",
            rep0.script_events
        );

        // 2. Sphere collider overlap_sphere & overlap_aabb hit outside [-1,1]^3 box within radius sqrt(3).
        {
            let mut w = scene
                .scene3d
                .entry(Scene3dId(0))
                .unwrap()
                .world
                .borrow_mut();
            assert_eq!(
                w.overlap_sphere([1.4, 0.0, 0.0], 0.1, u32::MAX).len(),
                1,
                "overlap_sphere must test circumsphere radius sqrt(3)"
            );
            assert_eq!(
                w.overlap_aabb([1.3, -0.1, -0.1], [1.5, 0.1, 0.1], u32::MAX)
                    .len(),
                1,
                "overlap_aabb must test sphere-aabb intersection for Sphere colliders"
            );
        }

        // 3. Registering a new image asset must bump Scene::revision for live Scene3d.
        let mut factory = nux_render_api::RecordingFactory::default();
        let img: Rc<dyn RenderImage> = Rc::from(
            factory
                .decode_image(&[0x89, 0x50, 0x4E, 0x47])
                .expect("image"),
        );
        let rev_before = scene.revision();
        scene.register_named_image_sized(7, "albedo.png", img, 2.0, 2.0);
        assert!(
            scene.revision() > rev_before,
            "registering Scene3d image texture must bump Scene::revision"
        );

        // 4. Failed initial update must stop time-dependent materials from scheduling.
        let fail_luau = r#"
            return function(scene)
                return {
                    update = function(self)
                        error("boom")
                    end,
                }
            end
        "#;
        let mut s2 = Scene::with_size(300.0, 300.0);
        s2.register_script_bytecode(1, "fail_r3.luau", compile_luau(fail_luau));
        s2.apply_command_buffer(&build_scene3d_box_batch(1, false))
            .expect("apply");
        {
            let e = s2.scene3d.entry(Scene3dId(0)).unwrap();
            assert!(e.init_failed);
            e.world.borrow_mut().materials.push(MaterialInstanceEntry {
                generation: 1,
                alive: true,
                shader_asset_id: 1,
                shader_ref: ScriptAssetRef::Name("time.wgsl".to_owned()),
                uniform_values: SharedStringMap::new(),
                ubo_bytes: Vec::new(),
                image_bindings: SharedU64Map::new(),
                video_bindings: SharedU64Map::new(),
                shader_flags: Material3dFlags::default(),
                alpha_mode_override: None,
                double_sided_override: None,
                uses_time: true,
                supports_instancing: false,
            });
        }
        assert!(
            !s2.scene3d.effective_owes_time(Scene3dId(0), &s2.tree),
            "failed initial update must disable time-dependent material scheduling"
        );
        let r2 = s2.step(0.016);
        assert!(!r2.owes_time);
    }

    #[test]
    fn round4_regressions_size_dt_bounds_mixed_runs_video_tokens_and_canvas_defaults() {
        use crate::script::{
            PROP_SCRIPT_INPUT_MODEL3D_ASSET_ID, PROP_SCRIPT_INPUT_VIDEO_ASSET_ID,
            TYPE_SCRIPT_INPUT_MODEL3D, TYPE_SCRIPT_INPUT_VIDEO,
        };

        // 1. Initial Scene3D callbacks observe solved parent 400x400 size (not default 300x300),
        //    and reactive `update(self)` on `step(0.0)` after `step(0.1)` observes `scene.dt == 0`.
        let luau = r#"
            return function(scene)
                return {
                    count = 0,
                    init = function(self)
                        scene:emit("init_w", scene.width)
                    end,
                    update = function(self)
                        scene:emit("upd_w", scene.width)
                        scene:emit("upd_dt", scene.dt)
                    end,
                    advance = function(self, dt)
                        return false
                    end,
                }
            end
        "#;
        let mut scene = Scene::with_size(800.0, 600.0);
        scene.register_script_bytecode(1, "r4_size.luau", compile_luau(luau));
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
        b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
        b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
        b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 400.0);
        b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
        b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 400.0);
        b.create(3, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
        b.set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
        b.create(4, TYPE_SCRIPT_INPUT_NUMBER, Some(ObjectRef::Id(3)), None);
        b.set_text(ObjectRef::Id(4), PROP_COMPONENT_NAME, "count");
        b.set_number(ObjectRef::Id(4), PROP_CUSTOM_NUMBER_VALUE, 1.0);
        scene.apply_command_buffer(&b.finish()).expect("apply");

        let init_ev = scene.step(0.1);
        let init_w = init_ev
            .script_events
            .iter()
            .find(|e| e.name == "init_w")
            .map(|e| e.payload.clone());
        let upd_w = init_ev
            .script_events
            .iter()
            .find(|e| e.name == "upd_w")
            .map(|e| e.payload.clone());
        assert_eq!(init_w, Some(ScriptEventPayload::Number(400.0)));
        assert_eq!(upd_w, Some(ScriptEventPayload::Number(400.0)));

        // Trigger input-driven `update` during a zero-duration step after a 0.1s step.
        let mut b2 = NxcbBuilder::new();
        b2.set_number(ObjectRef::Id(4), PROP_CUSTOM_NUMBER_VALUE, 2.0);
        scene.apply_command_buffer(&b2.finish()).expect("apply 2");
        let rep0 = scene.step(0.0);
        let upd_dt = rep0
            .script_events
            .iter()
            .find(|e| e.name == "upd_dt")
            .map(|e| e.payload.clone());
        assert_eq!(
            upd_dt,
            Some(ScriptEventPayload::Number(0.0)),
            "reactive update during step(0.0) must see scene.dt == 0"
        );

        // 2. hit_test and hit_test_nodes_with_bounds agree on parent-sized Scene3d node.
        let hit = scene.hit_test(50.0, 50.0);
        let bounds_hits = scene.hit_test_nodes_with_bounds(50.0, 50.0);
        assert!(hit.is_some());
        assert!(
            bounds_hits.iter().any(|(n, _)| Some(NodeIdx(*n)) == hit),
            "hit_test_nodes_with_bounds must include parent-sized Scene3d node"
        );

        // 3. Bound ScriptInputModel3d missing at init records waiting_models and recovers on late sync.
        let late_model_luau = r#"
            return function(scene)
                return {
                    init = function(self)
                        local b = self.hero:bounds()
                        scene:emit("hero_ok", b ~= nil)
                    end,
                }
            end
        "#;
        let mut s_late = Scene::with_size(300.0, 300.0);
        s_late.register_script_bytecode(1, "late_model.luau", compile_luau(late_model_luau));
        let mut bm = NxcbBuilder::new();
        bm.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
        bm.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
        bm.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
        bm.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 300.0);
        bm.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
        bm.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 300.0);
        bm.create(3, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
        bm.set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
        bm.create(4, TYPE_SCRIPT_INPUT_MODEL3D, Some(ObjectRef::Id(3)), None);
        bm.set_text(ObjectRef::Id(4), PROP_COMPONENT_NAME, "hero");
        bm.set_asset(
            ObjectRef::Id(4),
            PROP_SCRIPT_INPUT_MODEL3D_ASSET_ID,
            "hero.glb",
        );
        s_late.apply_command_buffer(&bm.finish()).expect("apply");
        {
            let e = s_late.scene3d.entry(Scene3dId(0)).unwrap();
            assert!(
                !e.initialized && !e.init_failed,
                "unresolved bound ScriptInputModel3d should defer initialization cleanly"
            );
            assert!(
                e.waiting_models
                    .iter()
                    .any(|m| m == &ScriptAssetRef::Name("hero.glb".to_owned())),
                "unresolved ScriptInputModel3d must be tracked in waiting_models: {:?}",
                e.waiting_models
            );
        }

        // 4. Existing <canvas> ScriptInputVideo keeps default paused=true, looping=false, muted=false.
        let mut s_canvas = Scene::with_size(200.0, 200.0);
        let mut bc = NxcbBuilder::new();
        bc.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
        bc.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
        bc.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
        bc.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0);
        bc.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
        bc.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0);
        bc.create(3, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None);
        bc.create(4, TYPE_SCRIPT_INPUT_VIDEO, Some(ObjectRef::Id(3)), None);
        bc.set_text(ObjectRef::Id(4), PROP_COMPONENT_NAME, "clip");
        bc.set_asset(
            ObjectRef::Id(4),
            PROP_SCRIPT_INPUT_VIDEO_ASSET_ID,
            "clip.mp4",
        );
        s_canvas.apply_command_buffer(&bc.finish()).expect("canvas");
        let vid = s_canvas.scripts.slot_hidden_video(0);
        let v_entry = s_canvas.videos.video(vid).expect("canvas video entry");
        assert!(
            v_entry.paused,
            "canvas ScriptInputVideo must stay paused by default"
        );
        assert!(
            !v_entry.looping,
            "canvas ScriptInputVideo must not force looping"
        );
        assert!(
            !v_entry.muted,
            "canvas ScriptInputVideo must not force mute"
        );

        // 5. Mixed-winding transparent instances preserve strict back-to-front depth order across runs.
        let stride = SCENE3D_INSTANCE_STRIDE as usize;
        let mut batch_data = vec![0u8; 3 * stride];
        let write_inst = |buf: &mut [u8], idx: usize, sx: f32, z: f32| {
            let off = idx * stride;
            let vals: [f32; 20] = [
                sx, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, z, 1.0, 1.0, 1.0, 1.0, 0.0,
                0.0, 0.0, 0.0,
            ];
            for (k, v) in vals.iter().enumerate() {
                buf[off + k * 4..off + (k + 1) * 4].copy_from_slice(&v.to_le_bytes());
            }
        };
        // Camera looking down -Z from origin: z=-9 -> depth=9 (pos), z=-5 -> depth=5 (neg), z=-2 -> depth=2 (pos).
        write_inst(&mut batch_data, 0, 1.0, -9.0);
        write_inst(&mut batch_data, 1, -1.0, -5.0);
        write_inst(&mut batch_data, 2, 1.0, -2.0);
        let mut cache = BatchStreamCache::new(&batch_data, 3, [0.0; 3], &model_math::IDENTITY);
        let mut streams = Vec::new();
        let mut rem = 64 * 1024u64;
        let runs = cache.subdraws(&batch_data, 0, true, &[], 16, &mut streams, &mut rem);
        assert_eq!(
            runs.len(),
            3,
            "interleaved pos/neg/pos must split into 3 depth-ordered runs"
        );
        assert!(!runs[0].mirrored_flip && (runs[0].sort_depth - 9.0).abs() < 1e-3);
        assert!(runs[1].mirrored_flip && (runs[1].sort_depth - 5.0).abs() < 1e-3);
        assert!(!runs[2].mirrored_flip && (runs[2].sort_depth - 2.0).abs() < 1e-3);

        // 6. Video input generation token invalidation rejects cached stale VideoId handles.
        let mut world = Scene3dWorld::new(
            NodeIdx::NONE,
            Rc::new(RefCell::new(Scene3dAssetRegistry::default())),
            Rc::new(Cell::new(1)),
        );
        let tok1 = world.bind_video_input("feed", VideoId(0));
        assert_eq!(
            world.resolve_video_token(tok1, VideoId(0)),
            Some(VideoId(0))
        );
        world.clear_video_input("feed");
        assert_eq!(world.resolve_video_token(tok1, VideoId(0)), None);
        let tok2 = world.bind_video_input("other", VideoId(0));
        assert_eq!(world.resolve_video_token(tok1, VideoId(0)), None);
        assert_eq!(
            world.resolve_video_token(tok2, VideoId(0)),
            Some(VideoId(0))
        );
    }

    #[test]
    fn round5_regressions_byte_caps_destroy_noncaptured_dx_remap_and_envelope() {
        use crate::shader::RegisteredShaderAsset;
        use nux_render_api::{
            ShaderGeometryKind, ShaderHookKind, ShaderInterface, ShaderReadFlags, TextureSlot,
        };

        // 1. Oversized emit payload is rejected by byte budget (never silently retained/evicted).
        let big_luau = r#"
            return function(scene)
                return {
                    init = function(self)
                        local s = string.rep("A", 20000)
                        local ok, err = pcall(function()
                            scene:emit("huge", s)
                        end)
                        scene:emit("rejected", not ok)
                    end,
                }
            end
        "#;
        let mut s_cap = Scene::with_size(300.0, 300.0);
        s_cap.register_script_bytecode(1, "cap.luau", compile_luau(big_luau));
        s_cap
            .apply_command_buffer(&build_scene3d_box_batch(1, false))
            .expect("apply");
        let rep = s_cap.step(0.0);
        assert!(
            rep.script_events
                .iter()
                .any(|e| e.name == "rejected" && e.payload == ScriptEventPayload::Bool(true)),
            "oversized emit payload must fail with limit error: {:?}",
            rep.script_events
        );

        // 2. Mesh3D:destroy() and Material3D:destroy() reclaim vertex & material budgets.
        let recycle_luau = r#"
            return function(scene)
                return {
                    init = function(self)
                        for i = 1, 12 do
                            local m = Mesh3D.plane(1, 1, 200, 150)
                            assert(m:alive())
                            m:destroy()
                            assert(not m:alive())
                        end
                        scene:emit("meshes_ok", true)
                    end,
                }
            end
        "#;
        let mut s_rec = Scene::with_size(300.0, 300.0);
        s_rec.register_script_bytecode(1, "recycle.luau", compile_luau(recycle_luau));
        s_rec
            .apply_command_buffer(&build_scene3d_box_batch(1, false))
            .expect("apply");
        let rep_rec = s_rec.step(0.0);
        assert!(
            rep_rec
                .script_events
                .iter()
                .any(|e| e.name == "meshes_ok" && e.payload == ScriptEventPayload::Bool(true)),
            "Mesh3D:destroy() must reclaim procedural vertex budget: {:?}",
            s_rec.scene3d.entry(Scene3dId(0)).unwrap().last_error
        );
        assert_eq!(
            s_rec
                .scene3d
                .entry(Scene3dId(0))
                .unwrap()
                .world
                .borrow()
                .total_procedural_verts,
            0
        );

        // 3. Non-captured pointerMove and pointerUp receive real (dx, dy) deltas.
        let ptr_luau = r#"
            return function(scene)
                return {
                    pointerDown = function(self, e)
                        -- intentionally NOT calling e:consume()
                    end,
                    pointerMove = function(self, e)
                        scene:emit("move_dx", e.dx)
                    end,
                    pointerUp = function(self, e)
                        scene:emit("up_dx", e.dx)
                    end,
                }
            end
        "#;
        let mut s_ptr = Scene::with_size(400.0, 400.0);
        s_ptr.register_script_bytecode(1, "ptr.luau", compile_luau(ptr_luau));
        s_ptr
            .apply_command_buffer(&build_scene3d_box_batch(1, false))
            .expect("apply");
        let _ = s_ptr.step(0.0);
        let _ = s_ptr.pointer_down_with_id(10.0, 20.0, 7);
        let _ = s_ptr.pointer_move_with_id(25.0, 20.0, 0.016, 7);
        let _ = s_ptr.pointer_up_with_id_and_idle(30.0, 20.0, 7, 0.0);
        let rep_ptr = s_ptr.step(0.0);
        assert!(
            rep_ptr
                .script_events
                .iter()
                .any(|e| e.name == "move_dx" && e.payload == ScriptEventPayload::Number(15.0)),
            "non-captured pointerMove must report dx=15: {:?}",
            rep_ptr.script_events
        );
        assert!(
            rep_ptr
                .script_events
                .iter()
                .any(|e| e.name == "up_dx" && e.payload == ScriptEventPayload::Number(5.0)),
            "non-captured pointerUp must report dx=5: {:?}",
            rep_ptr.script_events
        );

        // 4. Shader hot-reload remaps Material3D texture bindings by slot name (not binding index).
        let mut tbl = Scene3dTable::new();
        let make_mat_shader = |slots: Vec<(&str, u8)>| RegisteredShaderAsset {
            asset_id: 10,
            name: "mat.wgsl".to_owned(),
            artifact_bytes: std::sync::Arc::from([]),
            provenance: None,
            interface: ShaderInterface {
                hook_kind: ShaderHookKind::Material3d,
                geometry: ShaderGeometryKind::Quad,
                material_flags: Material3dFlags::default(),
                reads: ShaderReadFlags::default(),
                ubo_size: 0,
                fields: Vec::new(),
                textures: slots
                    .into_iter()
                    .map(|(n, b)| TextureSlot {
                        name: n.to_owned(),
                        group: 1,
                        binding: b,
                        sampled: true,
                    })
                    .collect(),
                passes: Vec::new(),
            },
        };
        tbl.sync_shader_asset(make_mat_shader(vec![("albedo", 0), ("mask", 2)]));
        let sid = tbl.alloc_scene3d(NodeIdx(1), None);
        let mh = {
            let mut w = tbl.entry(sid).unwrap().world.borrow_mut();
            let h = w
                .create_material(&ScriptAssetRef::Name("mat.wgsl".to_owned()))
                .expect("mat");
            let m = &mut w.materials[h.slot as usize];
            m.image_bindings.insert(
                0,
                (
                    "albedo".to_owned(),
                    ScriptAssetRef::Name("a.png".to_owned()),
                ),
            );
            m.image_bindings.insert(
                2,
                ("mask".to_owned(), ScriptAssetRef::Name("m.png".to_owned())),
            );
            h
        };
        // Swap binding indices and remove "mask" in reloaded shader.
        tbl.sync_shader_asset(make_mat_shader(vec![("other", 0), ("albedo", 4)]));
        {
            let w = tbl.entry(sid).unwrap().world.borrow();
            let m = &w.materials[mh.slot as usize];
            assert_eq!(m.image_bindings.len(), 1);
            assert_eq!(
                m.image_bindings.get(&4),
                Some(&(
                    "albedo".to_owned(),
                    ScriptAssetRef::Name("a.png".to_owned())
                ))
            );
        }

        // 5. Unchanged video bind_video_input preserves token; ScriptTable::validate_bytecode accepts signed envelope.
        let mut w_tok = Scene3dWorld::new(
            NodeIdx::NONE,
            Rc::new(RefCell::new(Scene3dAssetRegistry::default())),
            Rc::new(Cell::new(1)),
        );
        let t1 = w_tok.bind_video_input("cam", VideoId(3));
        let t2 = w_tok.bind_video_input("cam", VideoId(3));
        assert_eq!(
            t1, t2,
            "re-binding unchanged (name, VideoId) must preserve token"
        );

        let raw_bc = compile_luau("return function(scene) return {} end");
        let mut signed_env = Vec::with_capacity(1 + 64 + raw_bc.len());
        signed_env.push(0x81u8);
        signed_env.extend_from_slice(&[0xABu8; 64]);
        signed_env.extend_from_slice(&raw_bc);
        assert!(
            crate::script::ScriptTable::validate_bytecode(&signed_env),
            "ScriptTable::validate_bytecode must accept signed Scene3D envelopes"
        );
    }

    #[test]
    fn round6_regressions_mesh_bounds_invalidation_destroy_pointer_clear_and_signed_canvas() {
        // 1. update_mesh_positions invalidates entity world AABBs for raycast, and destroy_mesh
        //    detaches referencing entities from raycast/overlap.
        let mesh_luau = r#"
            return function(scene)
                local mesh = Mesh3D.box(1, 1, 1)
                local ent = scene:spawn(mesh, { collider = "aabb", tag = "box" })
                return {
                    shift = function(self)
                        local vcount = mesh:vertexCount()
                        local pos = {}
                        for i = 1, vcount do
                            pos[i] = vector.create(5 + ((i % 2 == 0) and 0.5 or -0.5), ((i % 4 < 2) and 0.5 or -0.5), ((i % 8 < 4) and 0.5 or -0.5))
                        end
                        mesh:updatePositions(pos, false)
                        local h = scene:raycast(vector.create(5, 0, 5), vector.create(0, 0, -1), 20)
                        scene:emit("shifted_hit", h.hit)
                    end,
                    nuke = function(self)
                        mesh:destroy()
                        local h = scene:raycast(vector.create(5, 0, 5), vector.create(0, 0, -1), 20)
                        scene:emit("after_destroy_hit", h.hit)
                    end,
                }
            end
        "#;
        let mut s = Scene::with_size(400.0, 400.0);
        s.register_script_bytecode(1, "mesh_r6.luau", compile_luau(mesh_luau));
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
        b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
        b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
        b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 400.0);
        b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
        b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 400.0);
        b.create(3, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
        b.set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
        b.create(
            4,
            crate::script::TYPE_SCRIPT_INPUT_TRIGGER,
            Some(ObjectRef::Id(3)),
            None,
        );
        b.set_text(ObjectRef::Id(4), PROP_COMPONENT_NAME, "shift");
        b.create(
            5,
            crate::script::TYPE_SCRIPT_INPUT_TRIGGER,
            Some(ObjectRef::Id(3)),
            None,
        );
        b.set_text(ObjectRef::Id(5), PROP_COMPONENT_NAME, "nuke");
        s.apply_command_buffer(&b.finish()).expect("apply");
        let _ = s.step(0.0);

        let mut b_shift = NxcbBuilder::new();
        b_shift.set_unsigned(
            ObjectRef::Id(4),
            crate::script::PROP_CUSTOM_TRIGGER_VALUE,
            1,
        );
        s.apply_command_buffer(&b_shift.finish()).expect("shift");
        let rep1 = s.step(0.0);
        assert!(
            rep1.script_events
                .iter()
                .any(|e| e.name == "shifted_hit" && e.payload == ScriptEventPayload::Bool(true)),
            "raycast after updatePositions must hit shifted bounds: {:?}",
            rep1.script_events
        );

        let mut b_nuke = NxcbBuilder::new();
        b_nuke.set_unsigned(
            ObjectRef::Id(5),
            crate::script::PROP_CUSTOM_TRIGGER_VALUE,
            1,
        );
        s.apply_command_buffer(&b_nuke.finish()).expect("nuke");
        let rep2 = s.step(0.0);
        assert!(
            rep2.script_events
                .iter()
                .any(|e| e.name == "after_destroy_hit"
                    && e.payload == ScriptEventPayload::Bool(false)),
            "raycast after mesh:destroy() must miss: {:?}",
            rep2.script_events
        );

        // 2. Uncaptured pointer leaving scene and releasing outside clears pointer history.
        let ptr_luau = r#"
            return function(scene)
                return {
                    pointerDown = function(self, e) end,
                    pointerMove = function(self, e)
                        scene:emit("move_dx", e.dx)
                    end,
                }
            end
        "#;
        let mut sp = Scene::with_size(800.0, 600.0);
        sp.register_script_bytecode(1, "ptr_r6.luau", compile_luau(ptr_luau));
        sp.apply_command_buffer(&build_scene3d_box_batch(1, false))
            .expect("apply");
        let _ = sp.step(0.0);
        let _ = sp.pointer_down_with_id(10.0, 10.0, 1);
        let _ = sp.pointer_move_with_id(20.0, 10.0, 0.016, 1);
        // Release OUTSIDE the 400x400 box!
        let _ = sp.pointer_up_with_id_and_idle(500.0, 500.0, 1, 0.0);
        let _ = sp.step(0.0);
        // Next gesture with same pointer_id=1 moving without down must not get stale dx from x=20!
        let _ = sp.pointer_move_with_id(300.0, 10.0, 0.016, 1);
        let rep_p = sp.step(0.0);
        assert!(
            rep_p
                .script_events
                .iter()
                .any(|e| e.name == "move_dx" && e.payload == ScriptEventPayload::Number(0.0)),
            "stale pointer history must be cleared on outside pointerUp: {:?}",
            rep_p.script_events
        );
    }

    #[test]
    fn round7_regressions_advance_event_cap_move_capture_refresh_layout_f32_emit_and_script_ids() {
        // 1. Advance-only callers cannot accumulate unbounded Scene3D events.
        let spam_luau = r#"
            return function(scene)
                return {
                    advance = function(self, dt)
                        scene:emit("tick", 1)
                        return true
                    end,
                }
            end
        "#;
        let mut s_adv = Scene::with_size(300.0, 300.0);
        s_adv.register_script_bytecode(1, "spam.luau", compile_luau(spam_luau));
        s_adv
            .apply_command_buffer(&build_scene3d_box_batch(1, false))
            .expect("apply");
        for _ in 0..400 {
            let _ = s_adv.advance(0.016);
        }
        let rep = s_adv.step(0.0);
        assert!(
            rep.script_events.len() <= MAX_PENDING_SCENE3D_EVENTS,
            "advance-only event retention must stay bounded: {}",
            rep.script_events.len()
        );

        // 2. Active drag consuming in pointerMove retains capture for outside pointerUp.
        let move_cap_luau = r#"
            return function(scene)
                return {
                    pointerDown = function(self, e)
                        -- intentionally wait until drag threshold in pointerMove
                    end,
                    pointerMove = function(self, e)
                        if e.dx > 5 then
                            e:consume()
                        end
                    end,
                    pointerUp = function(self, e)
                        scene:emit("got_up_at_x", e.x)
                    end,
                }
            end
        "#;
        let mut s_mc = Scene::with_size(800.0, 600.0);
        s_mc.register_script_bytecode(1, "move_cap.luau", compile_luau(move_cap_luau));
        s_mc.apply_command_buffer(&build_scene3d_box_batch(1, false))
            .expect("apply");
        let _ = s_mc.step(0.0);
        let _ = s_mc.pointer_down_with_id(20.0, 20.0, 4);
        let _ = s_mc.pointer_move_with_id(40.0, 20.0, 0.016, 4);
        // Release outside the 400x400 box — must still route to pointerUp!
        let _ = s_mc.pointer_up_with_id_and_idle(520.0, 20.0, 4, 0.0);
        let rep_mc = s_mc.step(0.0);
        assert!(
            rep_mc
                .script_events
                .iter()
                .any(|e| e.name == "got_up_at_x" && e.payload == ScriptEventPayload::Number(520.0)),
            "pointerMove capture must deliver outside pointerUp: {:?}",
            rep_mc.script_events
        );

        // 3. refresh_layout synchronizes Scene3D dimensions without advancing clocks.
        let mut s_rl = Scene::with_size(200.0, 100.0);
        s_rl.register_script_bytecode(
            1,
            "rl.luau",
            compile_luau("return function(scene) return {} end"),
        );
        let mut brl = NxcbBuilder::new();
        brl.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
        brl.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
        brl.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 7); // Percent
        brl.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 2, 100.0);
        brl.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 7); // Percent
        brl.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 2, 100.0);
        brl.create(3, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
        brl.set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
        s_rl.apply_command_buffer(&brl.finish()).expect("apply");
        s_rl.set_viewport_size(640.0, 480.0);
        s_rl.refresh_layout();
        let w = s_rl.scene3d.entry(Scene3dId(0)).unwrap().world.borrow();
        assert!((w.width - 640.0).abs() < 1.0 && (w.height - 480.0).abs() < 1.0);
        drop(w);

        // 4. scene:emit rejects f32-overflowing numbers (e.g. 1e40).
        let ovf_luau = r#"
            return function(scene)
                return {
                    init = function(self)
                        local ok = pcall(function() scene:emit("big", 1e40) end)
                        scene:emit("ovf_rejected", not ok)
                    end,
                }
            end
        "#;
        let mut s_ovf = Scene::with_size(300.0, 300.0);
        s_ovf.register_script_bytecode(1, "ovf.luau", compile_luau(ovf_luau));
        s_ovf
            .apply_command_buffer(&build_scene3d_box_batch(1, false))
            .expect("apply");
        let rep_ovf = s_ovf.step(0.0);
        assert!(
            rep_ovf
                .script_events
                .iter()
                .any(|e| e.name == "ovf_rejected" && e.payload == ScriptEventPayload::Bool(true)),
            "1e40 must be rejected at scene:emit boundary: {:?}",
            rep_ovf.script_events
        );
    }

    fn minimal_test_glb() -> Vec<u8> {
        let mut bin = Vec::new();
        for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
            bin.extend_from_slice(&f.to_le_bytes());
        }
        let json_str = format!(
            r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}}}}]}}],"nodes":[{{"mesh":0}}],"scenes":[{{"nodes":[0]}}],"scene":0}}"#,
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
        glb
    }

    #[test]
    fn round8_regressions_index_cap_press_move_late_init_hierarchy_rename_and_numeric_refs() {
        use crate::script::{PROP_SCRIPT_INPUT_MODEL3D_ASSET_ID, TYPE_SCRIPT_INPUT_MODEL3D};

        // 1. Aggregate procedural index cap, buffer release on destroy, and zero queued GPU evictions on unrendered scenes.
        {
            let reg = Rc::new(RefCell::new(Scene3dAssetRegistry::default()));
            let next_id = Rc::new(Cell::new(1u64));
            let mut w = Scene3dWorld::new(NodeIdx(1), reg, next_id);
            let verts = vec![
                PbrVertex {
                    position: [0.0, 0.0, 0.0],
                    normal: [0.0, 0.0, 1.0],
                    uv: [0.0, 0.0],
                    uv1: [0.0, 0.0],
                    color: [1.0; 4],
                };
                3
            ];
            let indices = vec![0u32, 1, 2].repeat(60_000); // 180,000 indices per mesh
            let mut handles = Vec::new();
            for _ in 0..4 {
                let bm = BakedMesh {
                    mesh: 0,
                    primitive: 0,
                    skin: None,
                    vertices: verts.clone(),
                    indices: indices.clone(),
                    local_center: [0.0; 3],
                };
                let b = compute_mesh_bounds(&bm);
                handles.push(w.alloc_procedural_mesh(bm, b, false).expect("fits cap"));
            }
            assert_eq!(w.total_procedural_indices, 720_000);
            // 5th mesh pushes total indices to 900,000 > MAX_SCENE3D_TOTAL_PROCEDURAL_INDICES (768,000).
            let bm_over = BakedMesh {
                mesh: 0,
                primitive: 0,
                skin: None,
                vertices: verts.clone(),
                indices: indices.clone(),
                local_center: [0.0; 3],
            };
            let b_over = compute_mesh_bounds(&bm_over);
            assert!(
                w.alloc_procedural_mesh(bm_over, b_over, false).is_err(),
                "aggregate procedural index budget must reject excessive index allocations"
            );
            // Destroying unrendered meshes releases all 4 buffer capacities and queues 0 GPU evictions.
            for h in handles {
                w.destroy_mesh(h);
                let entry = &w.meshes[h.slot as usize];
                assert_eq!(entry.mesh.vertices.capacity(), 0);
                assert_eq!(entry.mesh.indices.capacity(), 0);
                assert_eq!(entry.vertex_bytes.capacity(), 0);
                assert_eq!(entry.index_bytes.capacity(), 0);
            }
            assert_eq!(w.total_procedural_indices, 0);
            assert_eq!(w.live_mesh_count, 0);
            assert!(
                w.evicted_gpu_mesh_ids.is_empty(),
                "unrendered destroyed meshes must not accumulate pending GPU evictions"
            );
        }

        // 2. Pressable Box parent + Scene3D child consuming pointerMove must never leave pressed_node stuck.
        {
            let move_consume_luau = r#"
                return function(scene)
                    return {
                        pointerMove = function(self, e)
                            e:consume()
                        end,
                    }
                end
            "#;
            let mut s = Scene::with_size(300.0, 300.0);
            s.register_script_bytecode(1, "mc.luau", compile_luau(move_consume_luau));
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0);
            b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0);
            b.set_unsigned(ObjectRef::Id(2), css_keys::PRESSABLE, 1);
            b.create(3, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            s.apply_command_buffer(&b.finish()).expect("apply");
            let _ = s.step(0.016);
            let down = s.pointer_down_with_id(50.0, 50.0, 1);
            assert!(down.pressed_node.is_some());
            // Move inside and then outside, then back inside — pressable retains ownership.
            let mv1 = s.pointer_move_with_id(60.0, 60.0, 0.016, 1);
            assert!(mv1.script_captured.is_none());
            let mv2 = s.pointer_move_with_id(250.0, 250.0, 0.016, 1);
            assert!(mv2.script_captured.is_none());
            let mv3 = s.pointer_move_with_id(70.0, 70.0, 0.016, 1);
            assert!(mv3.script_captured.is_none());
            let _ = s.pointer_up_with_id_and_idle(70.0, 70.0, 1, 0.0);
            assert!(
                s.input.pressed_node().is_none(),
                "pressed_node must clear cleanly on release without being hijacked by script move capture"
            );
        }

        // 3. Init-only controller with late-arriving bound ScriptInputModel3d spawns real Model, not Empty.
        {
            let spawn_luau = r#"
                return function(scene)
                    return {
                        init = function(self)
                            self.ent = scene:spawn(self.hero)
                        end,
                    }
                end
            "#;
            let mut s = Scene::with_size(300.0, 300.0);
            s.register_script_bytecode(1, "spawn_hero.luau", compile_luau(spawn_luau));
            let mut bm = NxcbBuilder::new();
            bm.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            bm.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
            bm.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
            bm.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 300.0);
            bm.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
            bm.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 300.0);
            bm.create(3, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            bm.set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            bm.create(4, TYPE_SCRIPT_INPUT_MODEL3D, Some(ObjectRef::Id(3)), None);
            bm.set_text(ObjectRef::Id(4), PROP_COMPONENT_NAME, "hero");
            bm.set_asset(
                ObjectRef::Id(4),
                PROP_SCRIPT_INPUT_MODEL3D_ASSET_ID,
                "hero.glb",
            );
            s.apply_command_buffer(&bm.finish()).expect("apply");
            assert!(
                !s.scene3d.entry(Scene3dId(0)).unwrap().initialized,
                "init must defer while bound hero.glb has not arrived yet"
            );
            s.register_model3d_asset(5, "hero.glb", &minimal_test_glb())
                .expect("register hero.glb");
            let _ = s.step(0.016);
            let e = s.scene3d.entry(Scene3dId(0)).unwrap();
            assert!(e.initialized && !e.init_failed);
            let w = e.world.borrow();
            assert_eq!(w.live_entity_count, 1);
            assert!(
                matches!(w.source[0], EntityGeometrySource::Model { asset_id: 5, .. }),
                "late-arriving bound model must spawn real Model geometry, got {:?}",
                w.source[0]
            );
        }

        // 4. LayoutComponent -> Node -> Scene3d shares identical dimensions across init, draw, and hit-testing.
        {
            let mut s = Scene::with_size(400.0, 400.0);
            s.register_script_bytecode(
                1,
                "hier.luau",
                compile_luau("return function(scene) return {} end"),
            );
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 220.0);
            b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 140.0);
            b.create(3, 2 /* TYPE_NODE */, Some(ObjectRef::Id(1)), None);
            b.create(4, TYPE_SCENE3D, Some(ObjectRef::Id(3)), None);
            b.set_unsigned(ObjectRef::Id(4), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            s.apply_command_buffer(&b.finish()).expect("apply");
            let _ = s.step(0.016);
            let s3_node = s.resolve_ref(ObjectRef::Id(4)).expect("s3 node");
            let (rw, rh) = resolve_scene3d_dimensions(&s.tree, &s.layout, &s.transforms, s3_node);
            assert!((rw - 220.0).abs() < 1.0 && (rh - 140.0).abs() < 1.0);
            {
                let w = s.scene3d.entry(Scene3dId(0)).unwrap().world.borrow();
                assert!((w.width - 220.0).abs() < 1.0 && (w.height - 140.0).abs() < 1.0);
            }
            assert_eq!(
                s.hit_test(110.0, 70.0),
                Some(s3_node),
                "hit_test must hit Scene3d under LayoutComponent -> Node -> Scene3d"
            );
            assert_ne!(s.hit_test(260.0, 70.0), Some(s3_node));
        }

        // 5. Renaming a script asset with unchanged bytecode evicts old alias and binds waiting named Scene3D.
        {
            let bc = compile_luau(
                "return function(scene) return { init = function(self) scene:emit('bound', true) end } end",
            );
            let mut s = Scene::with_size(300.0, 300.0);
            s.register_script_bytecode(1, "old.luau", bc.clone());
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_asset(ObjectRef::Id(2), PROP_SCENE3D_SCRIPT_ASSET_ID, "new.luau");
            s.apply_command_buffer(&b.finish()).expect("apply");
            assert_eq!(
                s.scene3d.entry(Scene3dId(0)).unwrap().script_asset_id,
                u32::MAX
            );
            s.register_script_bytecode(1, "new.luau", bc);
            let rep = s.step(0.016);
            let e = s.scene3d.entry(Scene3dId(0)).unwrap();
            assert_eq!(e.script_asset_id, 1);
            assert!(e.initialized);
            assert!(
                rep.script_events
                    .iter()
                    .any(|ev| ev.name == "bound" && ev.payload == ScriptEventPayload::Bool(true)),
                "renamed unchanged-bytecode script must bind waiting named controller: {:?}",
                rep.script_events
            );
            assert!(!s.scene3d.script_names.contains_key("old.luau"));
        }

        // 6. Explicit numeric model reference ID 12 cannot be hijacked by asset ID 13 named "#12".
        {
            let glb = minimal_test_glb();
            let luau = r#"
                return function(scene)
                    return {
                        init = function(self)
                            scene:spawn(self.hero)
                        end,
                    }
                end
            "#;
            let mut s = Scene::with_size(300.0, 300.0);
            s.register_script_bytecode(1, "numref.luau", compile_luau(luau));
            s.register_model3d_asset(12, "real_hero.glb", &glb)
                .expect("reg 12");
            s.register_model3d_asset(13, "#12", &glb).expect("reg 13");
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            b.create(3, TYPE_SCRIPT_INPUT_MODEL3D, Some(ObjectRef::Id(2)), None);
            b.set_text(ObjectRef::Id(3), PROP_COMPONENT_NAME, "hero");
            b.set_unsigned(ObjectRef::Id(3), PROP_SCRIPT_INPUT_MODEL3D_ASSET_ID, 12);
            s.apply_command_buffer(&b.finish()).expect("apply");
            let _ = s.step(0.016);
            let e = s.scene3d.entry(Scene3dId(0)).unwrap();
            let w = e.world.borrow();
            assert!(
                matches!(
                    w.source[0],
                    EntityGeometrySource::Model { asset_id: 12, .. }
                ),
                "unsigned asset ID 12 must resolve to 12 even when ID 13 is named '#12', got {:?}",
                w.source[0]
            );
        }
    }

    fn build_test_glb_with_materials_and_unnamed_anim(
        mat_names: &[&str],
        with_anim: bool,
    ) -> Vec<u8> {
        let mut bin = Vec::new();
        for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
            bin.extend_from_slice(&f.to_le_bytes());
        }
        if with_anim {
            for f in [0.0f32, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0] {
                bin.extend_from_slice(&f.to_le_bytes());
            }
        }
        let mats_json: Vec<String> = mat_names
            .iter()
            .map(|n| format!(r#"{{"name":"{n}"}}"#))
            .collect();
        let mats_section = if mats_json.is_empty() {
            String::new()
        } else {
            format!(r#","materials":[{}]"#, mats_json.join(","))
        };
        let prim_mat = if mat_names.is_empty() {
            ""
        } else {
            r#","material":0"#
        };
        let json_str = if with_anim {
            format!(
                r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}},{{"buffer":0,"byteOffset":36,"byteLength":8}},{{"buffer":0,"byteOffset":44,"byteLength":24}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}},{{"bufferView":1,"componentType":5126,"count":2,"type":"SCALAR","min":[0],"max":[1]}},{{"bufferView":2,"componentType":5126,"count":2,"type":"VEC3"}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}}{prim_mat}}}]}}],"nodes":[{{"mesh":0}}],"scenes":[{{"nodes":[0]}}],"scene":0,"animations":[{{"samplers":[{{"input":1,"output":2}}],"channels":[{{"sampler":0,"target":{{"node":0,"path":"translation"}}}}]}}]{mats_section}}}"#,
                bin.len()
            )
        } else {
            format!(
                r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}}{prim_mat}}}]}}],"nodes":[{{"mesh":0}}],"scenes":[{{"nodes":[0]}}],"scene":0{mats_section}}}"#,
                bin.len()
            )
        };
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
        glb
    }

    #[test]
    fn round9_regressions_release_ownership_unnamed_clips_sync_spawn_budget_time_missing_cutoff_rebind_bounds()
     {
        // 1. Pressing a pressable box, moving onto a sibling Scene3D, and releasing must NOT deliver pointerUp to Scene3D.
        {
            let up_luau = r#"
                return function(scene)
                    return {
                        pointerUp = function(self, e)
                            scene:emit("unexpected_up", true)
                            e:consume()
                        end,
                    }
                end
            "#;
            let mut s = Scene::with_size(200.0, 300.0);
            s.register_script_bytecode(1, "up.luau", compile_luau(up_luau));
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0);
            b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 100.0);
            b.set_unsigned(ObjectRef::Id(2), css_keys::PRESSABLE, 1);
            b.create(
                3,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Loaded(0)),
                Some(ObjectRef::Id(1)),
            );
            b.create(4, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(3)), None);
            b.set_unsigned(ObjectRef::Id(4), css_keys::WIDTH_KIND, 1);
            b.set_number(ObjectRef::Id(4), css_keys::WIDTH_KIND + 1, 200.0);
            b.set_unsigned(ObjectRef::Id(4), css_keys::HEIGHT_KIND, 1);
            b.set_number(ObjectRef::Id(4), css_keys::HEIGHT_KIND + 1, 150.0);
            b.create(5, TYPE_SCENE3D, Some(ObjectRef::Id(3)), None);
            b.set_unsigned(ObjectRef::Id(5), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            s.apply_command_buffer(&b.finish()).expect("apply");
            let _ = s.step(0.016);
            let down = s.pointer_down_with_id(50.0, 50.0, 1);
            assert!(down.pressed_node.is_some());
            let _ = s.pointer_move_with_id(50.0, 160.0, 0.016, 1);
            let _ = s.pointer_up_with_id_and_idle(50.0, 160.0, 1, 0.0);
            let rep = s.step(0.0);
            assert!(
                rep.script_events.is_empty(),
                "canceled press released over Scene3D sibling must not invoke pointerUp: {:?}",
                rep.script_events
            );
        }

        // 2. Enumerated unnamed glTF animation clips ("clip_0") are playable and report duration.
        {
            let glb = build_test_glb_with_materials_and_unnamed_anim(&["Body", "Glass"], true);
            let luau = r#"
                return function(scene)
                    local m = scene:model("anim.glb")
                    local e = scene:spawn(m)
                    local c = m:clips()[1]
                    e:playClip(c)
                    scene:emit("clip", c)
                    scene:emit("dur", e:clipDuration(c))
                    return {}
                end
            "#;
            let mut s = Scene::with_size(300.0, 300.0);
            s.register_model3d_asset(5, "anim.glb", &glb).expect("glb");
            s.register_script_bytecode(1, "anim.luau", compile_luau(luau));
            s.apply_command_buffer(&build_scene3d_box_batch(1, false))
                .expect("apply");
            let rep = s.step(0.016);
            assert!(rep.script_events.iter().any(|e| {
                e.name == "clip" && e.payload == ScriptEventPayload::String("clip_0".to_owned())
            }));
            assert!(
                rep.script_events
                    .iter()
                    .any(|e| e.name == "dur" && e.payload == ScriptEventPayload::Number(1.0))
            );
            let anim = s
                .scene3d
                .entry(Scene3dId(0))
                .unwrap()
                .world
                .borrow()
                .anim_state[0]
                .clone()
                .expect("anim state");
            assert_eq!(anim.clip_index, Some(0));
            assert!(anim.playing);
            s.register_model3d_asset(5, "anim.glb", &glb)
                .expect("reload");
            let anim_after = s
                .scene3d
                .entry(Scene3dId(0))
                .unwrap()
                .world
                .borrow()
                .anim_state[0]
                .clone()
                .expect("anim after");
            assert_eq!(anim_after.clip_index, Some(0));
        }

        // 3. Duplicate script names across two IDs must not reset controller on unrelated asset syncs.
        {
            let mut ef = EngineFile::new_empty(300.0, 300.0).expect("ef");
            let bc1 = compile_luau(
                "return function(scene) return { init = function(self) scene:emit('init', 1) end } end",
            );
            let bc2 = compile_luau(
                "return function(scene) return { init = function(self) scene:emit('init', 2) end } end",
            );
            ef.register_script_with_id(1, "dup.luau", bc1);
            ef.register_script_with_id(2, "dup.luau", bc2);
            let mut p = ef.instantiate(0).expect("inst");
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_asset(ObjectRef::Id(2), PROP_SCENE3D_SCRIPT_ASSET_ID, "dup.luau");
            p.scene.apply_command_buffer(&b.finish()).expect("apply");
            let first = p.step(&EngineStepInput::default()).expect("step 1");
            assert_eq!(first.script_events.len(), 1);
            ef.register_script_with_id(
                3,
                "other.luau",
                compile_luau("return function(scene) return {} end"),
            );
            let second = p.step(&EngineStepInput::default()).expect("step 2");
            assert!(
                second.script_events.is_empty(),
                "unrelated asset revision must not reset named controller: {:?}",
                second.script_events
            );
        }

        // 4-8. Parent rollback, live step_budget tightening, time-dependent material geometry guard,
        // bounded post-init missing-asset tracking, and effective Mask alpha cutoff.
        {
            let luau = r#"
                return function(scene)
                    local tmp = scene:spawn()
                    tmp:destroy()
                    local ok = pcall(function() scene:spawn({ parent = tmp }) end)
                    scene:emit("spawn_failed", not ok)
                    local m = Mesh3D.box(1, 1, 1)
                    local e = scene:spawn(m)
                    return {
                        advance = function(self, dt)
                            for k = 1, 50 do
                                pcall(function() scene:model("missing_" .. tostring(k)) end)
                            end
                            return false
                        end,
                    }
                end
            "#;
            let mut s = Scene::with_size(300.0, 300.0);
            s.register_script_bytecode(1, "ops.luau", compile_luau(luau));
            s.apply_command_buffer(&build_scene3d_box_batch(1, false))
                .expect("apply");
            let rep = s.step(0.016);
            assert!(rep.script_events.iter().any(|e| {
                e.name == "spawn_failed" && e.payload == ScriptEventPayload::Bool(true)
            }));
            {
                let e = s.scene3d.entry(Scene3dId(0)).unwrap();
                let mut w = e.world.borrow_mut();
                assert_eq!(w.live_entity_count, 1);
                assert!(w.missing_models.is_empty());
                w.materials.push(MaterialInstanceEntry {
                    generation: 1,
                    alive: true,
                    shader_asset_id: 1,
                    shader_ref: ScriptAssetRef::Name("time.wgsl".to_owned()),
                    uniform_values: SharedStringMap::new(),
                    ubo_bytes: Vec::new(),
                    image_bindings: SharedU64Map::new(),
                    video_bindings: SharedU64Map::new(),
                    shader_flags: Material3dFlags::default(),
                    alpha_mode_override: Some(1),
                    double_sided_override: None,
                    uses_time: true,
                    supports_instancing: false,
                });
                let mh = Material3dHandle {
                    slot: 0,
                    generation: 1,
                };
                let (am, _, ac) = resolve_material_flags(&w, Some(0), 0, false, 0.0);
                assert_eq!(am, 1);
                assert!((ac - 0.5).abs() < 1e-6);
                let box_slot = w.alive.iter().position(|&a| a).unwrap();
                w.default_material[box_slot] = Some(mh);
                assert!(w.has_time_dependent_material());
                let mesh_h = Mesh3dHandle {
                    slot: 0,
                    generation: w.meshes[0].generation,
                };
                w.destroy_mesh(mesh_h);
                assert!(!w.has_time_dependent_material());
            }
            let loop_luau = r#"
                return function(scene)
                    return {
                        advance = function(self, dt)
                            local x = 0
                            for i = 1, 10000 do x = x + i end
                            return true
                        end,
                    }
                end
            "#;
            let mut sb = Scene::with_size(300.0, 300.0);
            sb.register_script_bytecode(1, "loop.luau", compile_luau(loop_luau));
            sb.apply_command_buffer(&build_scene3d_box_batch(1, false))
                .expect("apply");
            sb.scene3d.set_step_budget(5);
            let _ = sb.step(0.016);
            assert_eq!(
                sb.scene3d.entry(Scene3dId(0)).unwrap().last_error,
                Some(ScriptError::BudgetExceeded)
            );
        }

        // 9. Named setMaterial override rebinds when replacement GLB reorders materials.
        {
            let glb_v1 = build_test_glb_with_materials_and_unnamed_anim(&["Body", "Glass"], false);
            let glb_v2 = build_test_glb_with_materials_and_unnamed_anim(&["Glass", "Body"], false);
            let mut s = Scene::with_size(300.0, 300.0);
            s.register_model3d_asset(9, "car.glb", &glb_v1).expect("v1");
            s.scene3d.sync_shader_asset(RegisteredShaderAsset {
                asset_id: 2,
                name: "paint.wgsl".to_owned(),
                artifact_bytes: std::sync::Arc::from([]),
                provenance: None,
                interface: nux_render_api::ShaderInterface {
                    hook_kind: ShaderHookKind::Material3d,
                    geometry: nux_render_api::ShaderGeometryKind::Quad,
                    material_flags: Material3dFlags::default(),
                    reads: nux_render_api::ShaderReadFlags::default(),
                    ubo_size: 0,
                    fields: Vec::new(),
                    textures: Vec::new(),
                    passes: Vec::new(),
                },
            });
            let luau = r#"
                return function(scene)
                    local m = scene:model("car.glb")
                    local mat = scene:material("paint.wgsl")
                    local e = scene:spawn(m)
                    e:setMaterial(mat, "Body")
                    return {}
                end
            "#;
            s.register_script_bytecode(1, "car.luau", compile_luau(luau));
            s.apply_command_buffer(&build_scene3d_box_batch(1, false))
                .expect("apply");
            let _ = s.step(0.016);
            {
                let w = s.scene3d.entry(Scene3dId(0)).unwrap().world.borrow();
                assert!(w.slot_materials[0].contains_key(&0));
                assert!(!w.slot_materials[0].contains_key(&1));
            }
            s.register_model3d_asset(9, "car.glb", &glb_v2).expect("v2");
            {
                let w = s.scene3d.entry(Scene3dId(0)).unwrap().world.borrow();
                assert!(
                    !w.slot_materials[0].contains_key(&0) && w.slot_materials[0].contains_key(&1),
                    "named material override 'Body' must rebind from slot 0 to slot 1: {:?}",
                    w.slot_materials[0]
                );
            }
        }

        // 10. node_world_bounds reports bounds for LayoutComponent -> Node -> Scene3d.
        {
            let mut s = Scene::with_size(400.0, 400.0);
            s.register_script_bytecode(
                1,
                "wb.luau",
                compile_luau("return function(scene) return {} end"),
            );
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 210.0);
            b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 130.0);
            b.create(3, 2 /* TYPE_NODE */, Some(ObjectRef::Id(1)), None);
            b.create(4, TYPE_SCENE3D, Some(ObjectRef::Id(3)), None);
            b.set_unsigned(ObjectRef::Id(4), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            s.apply_command_buffer(&b.finish()).expect("apply");
            let _ = s.step(0.016);
            let s3_node = s.resolve_ref(ObjectRef::Id(4)).expect("s3 node");
            let wb = s
                .node_world_bounds(s3_node.0)
                .expect("node_world_bounds must succeed for LayoutComponent -> Node -> Scene3d");
            assert!(((wb.max_x - wb.min_x) - 210.0).abs() < 1.0);
            assert!(((wb.max_y - wb.min_y) - 130.0).abs() < 1.0);
        }
    }

    #[test]
    fn round10_regressions_settle_errors_transitions_batch_interleave_colors_u16_morph_dpr_and_seed()
     {
        use crate::motion::{
            PROP_PROP_TRANSITION_DURATION, PROP_PROP_TRANSITION_KEY, TYPE_PROPERTY_TRANSITION,
        };
        use crate::script::{PROP_CUSTOM_COLOR_VALUE, TYPE_SCRIPT_INPUT_COLOR};

        // 1. Driver settle round runs reactive `update` and reconciles dirty Scene3D
        //    `advance(self, 0.0)` once for newly written inputs, preserves `owes_time == true`,
        //    and does NOT replay `advance` on subsequent clean `step_settle()`.
        {
            struct ReactDriver {
                writes: u32,
            }
            impl EngineDriver for ReactDriver {
                fn drive(
                    &mut self,
                    round: EngineDriverRound<'_>,
                    writer: &mut EngineWriter<'_>,
                ) -> Result<(), String> {
                    if round.events.iter().any(
                        |ev| matches!(ev, EnginePlayerEvent::ScriptEvent(se) if se.name == "tick"),
                    ) && self.writes == 0
                    {
                        self.writes += 1;
                        let mut b = NxcbBuilder::new();
                        b.set_number(ObjectRef::Id(4), PROP_CUSTOM_NUMBER_VALUE, 42.0);
                        writer
                            .apply_command_buffer(&b.finish())
                            .map_err(|e| format!("{e:?}"))?;
                    }
                    Ok(())
                }
            }

            let luau = r#"
                return function(scene)
                    return {
                        speed = 0,
                        advCalls = 0,
                        updSeen = 0,
                        update = function(self)
                            self.updSeen = self.speed
                            if self.speed == 42 then
                                scene:emit("updated", 42)
                            end
                        end,
                        advance = function(self, dt)
                            self.advCalls += 1
                            scene:emit("tick", self.advCalls * 100 + (if dt == 0 then 0 else 1))
                            return true
                        end,
                    }
                end
            "#;
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0);
            b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0);
            b.create(3, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            b.create(4, TYPE_SCRIPT_INPUT_NUMBER, Some(ObjectRef::Id(3)), None);
            b.set_text(ObjectRef::Id(4), PROP_COMPONENT_NAME, "speed");
            b.set_number(ObjectRef::Id(4), PROP_CUSTOM_NUMBER_VALUE, 0.0);
            let mut file = EngineFile::new_empty(200.0, 200.0).expect("file");
            file.register_script_with_id(1, "settle.luau", compile_luau(luau));
            let mut player = file.instantiate(0).expect("player");
            player
                .scene
                .apply_command_buffer(&b.finish())
                .expect("apply");
            player.set_driver(Some(Box::new(ReactDriver { writes: 0 })));

            let out = player
                .step(&EngineStepInput {
                    dt: 0.016,
                    ..EngineStepInput::default()
                })
                .expect("step");
            let tick_payloads: Vec<_> = out
                .script_events
                .iter()
                .filter(|ev| ev.name == "tick")
                .map(|ev| ev.payload.clone())
                .collect();
            assert_eq!(
                tick_payloads,
                vec![
                    ScriptEventPayload::Number(101.0),
                    ScriptEventPayload::Number(200.0),
                ],
                "primary frame advance(dt>0) + dirty settle advance(dt=0) must run in order"
            );
            assert!(
                out.script_events.iter().any(
                    |ev| ev.name == "updated" && ev.payload == ScriptEventPayload::Number(42.0)
                ),
                "reactive update must still run during settle when driver writes an input"
            );
            assert!(
                out.owes_time,
                "settle round must preserve owes_time=true for running advance controllers"
            );

            // Subsequent clean step_settle() must NOT replay advance while preserving owes_time.
            let clean = player.step_settle().expect("clean step_settle");
            assert!(clean.owes_time);
            assert_eq!(clean.advance.scene3d.scenes_advanced, 0);
            assert!(
                clean.script_events.is_empty(),
                "clean step_settle must not replay advance(): {:?}",
                clean.script_events
            );
        }

        // 2. Lifecycle failures in update, advance, and resize stop scheduling further frames.
        {
            // (a) Post-init update failure stops advance & clip/time-dependent scheduling.
            let luau_upd = r#"
                return function(scene)
                    local m = Mesh3D.box(1, 1, 1)
                    scene:spawn(m)
                    return {
                        boom = 0,
                        advCount = 0,
                        update = function(self)
                            if self.boom > 0 then
                                error("post-init update boom")
                            end
                        end,
                        advance = function(self, dt)
                            self.advCount += 1
                            scene:emit("adv", self.advCount)
                            return true
                        end,
                    }
                end
            "#;
            let mut s = Scene::with_size(200.0, 200.0);
            s.register_script_bytecode(1, "upd_fail.luau", compile_luau(luau_upd));
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            b.create(3, TYPE_SCRIPT_INPUT_NUMBER, Some(ObjectRef::Id(2)), None);
            b.set_text(ObjectRef::Id(3), PROP_COMPONENT_NAME, "boom");
            b.set_number(ObjectRef::Id(3), PROP_CUSTOM_NUMBER_VALUE, 0.0);
            s.apply_command_buffer(&b.finish()).expect("apply");
            let r1 = s.step(0.016);
            assert!(r1.owes_time);
            assert_eq!(r1.script_events.len(), 1);

            let mut b2 = NxcbBuilder::new();
            b2.set_number(ObjectRef::Id(3), PROP_CUSTOM_NUMBER_VALUE, 1.0);
            s.apply_command_buffer(&b2.finish()).expect("trigger boom");
            let r2 = s.step(0.016);
            assert!(
                !r2.owes_time,
                "failed reactive update must stop controller from scheduling frames"
            );
            assert!(
                r2.script_events.is_empty(),
                "advance must not run after reactive update failure"
            );
            assert!(s.scene3d.entry(Scene3dId(0)).unwrap().init_failed);

            // (b) Resize failure records last_error and stops controller.
            let luau_res = r#"
                return function(scene)
                    return {
                        resize = function(self, w, h)
                            error("resize boom")
                        end,
                        advance = function(self, dt) return true end,
                    }
                end
            "#;
            let mut sr = Scene::with_size(200.0, 200.0);
            sr.register_script_bytecode(1, "res_fail.luau", compile_luau(luau_res));
            let mut br = NxcbBuilder::new();
            br.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            br.create(2, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            br.set_unsigned(ObjectRef::Id(2), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            sr.apply_command_buffer(&br.finish()).expect("apply");
            let _ = sr.step(0.016);
            assert!(sr.scene3d.notify_resize(Scene3dId(0), 320.0, 240.0));
            let er = sr.scene3d.entry(Scene3dId(0)).unwrap();
            assert!(er.init_failed);
            assert!(er.last_error.is_some());
            assert!(!sr.scene3d.effective_owes_time(Scene3dId(0), &sr.tree));
        }

        // 3. PropertyTransition on Scene3D ScriptInputNumber & ScriptInputColor starts from live values.
        {
            let luau = r#"
                return function(scene)
                    return {
                        val = 10,
                        tint = Color.rgb(0, 0, 0),
                        update = function(self)
                            scene:emit("val", self.val)
                            scene:emit("tint", self.tint)
                        end,
                    }
                end
            "#;
            let mut s = Scene::with_size(200.0, 200.0);
            s.register_script_bytecode(1, "trans.luau", compile_luau(luau));
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            b.create(3, TYPE_SCRIPT_INPUT_NUMBER, Some(ObjectRef::Id(2)), None);
            b.set_text(ObjectRef::Id(3), PROP_COMPONENT_NAME, "val");
            b.set_number(ObjectRef::Id(3), PROP_CUSTOM_NUMBER_VALUE, 10.0);
            b.create(4, TYPE_PROPERTY_TRANSITION, Some(ObjectRef::Id(3)), None);
            b.set_unsigned(
                ObjectRef::Id(4),
                PROP_PROP_TRANSITION_KEY,
                u32::from(PROP_CUSTOM_NUMBER_VALUE),
            );
            b.set_number(ObjectRef::Id(4), PROP_PROP_TRANSITION_DURATION, 1.0);
            b.create(5, TYPE_SCRIPT_INPUT_COLOR, Some(ObjectRef::Id(2)), None);
            b.set_text(ObjectRef::Id(5), PROP_COMPONENT_NAME, "tint");
            b.set_color(ObjectRef::Id(5), PROP_CUSTOM_COLOR_VALUE, 0xFF00_0000);
            b.create(6, TYPE_PROPERTY_TRANSITION, Some(ObjectRef::Id(5)), None);
            b.set_unsigned(
                ObjectRef::Id(6),
                PROP_PROP_TRANSITION_KEY,
                u32::from(PROP_CUSTOM_COLOR_VALUE),
            );
            b.set_number(ObjectRef::Id(6), PROP_PROP_TRANSITION_DURATION, 1.0);
            s.apply_command_buffer(&b.finish()).expect("apply");
            let _ = s.step(0.0);

            // Start transitions via driver writes: 10 -> 20 and black -> white over 1.0s.
            assert!(s.set_driver_number(ObjectRef::Id(3), PROP_CUSTOM_NUMBER_VALUE, 20.0));
            assert!(s.set_driver_color(ObjectRef::Id(5), PROP_CUSTOM_COLOR_VALUE, 0xFFFF_FFFF));
            let mid = s.step(0.5);
            let num_mid = mid.script_events.iter().rev().find_map(|e| {
                if e.name == "val"
                    && let ScriptEventPayload::Number(v) = e.payload
                {
                    Some(v)
                } else {
                    None
                }
            });
            assert!(
                num_mid.is_some_and(|v| (v - 15.0).abs() < 0.25),
                "number transition must interpolate from live 10.0 -> 20.0 (expected ~15.0, got {num_mid:?})"
            );
            let col_mid = mid.script_events.iter().rev().find_map(|e| {
                if e.name == "tint"
                    && let ScriptEventPayload::Number(v) = e.payload
                {
                    Some(v as i64 as u32)
                } else {
                    None
                }
            });
            let r_mid = col_mid.map(|c| (c >> 16) & 0xFF).unwrap_or(0);
            assert!(
                (100..=155).contains(&r_mid),
                "color transition must interpolate from black -> white instead of snapping (got {col_mid:#x?}, r={r_mid})"
            );
        }

        // 4. Transparent batch splits around overlapping transparent entity depth (9, 5, 2).
        {
            let stride = SCENE3D_INSTANCE_STRIDE as usize;
            let mut batch_data = vec![0u8; 3 * stride];
            let write_inst = |buf: &mut [u8], i: usize, z: f32| {
                let off = i * stride;
                let vals: [f32; 20] = [
                    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, z, 1.0, 1.0, 1.0, 0.5,
                    0.0, 0.0, 0.0, 0.0,
                ];
                for (k, v) in vals.iter().enumerate() {
                    buf[off + k * 4..off + (k + 1) * 4].copy_from_slice(&v.to_le_bytes());
                }
            };
            write_inst(&mut batch_data, 0, -9.0);
            write_inst(&mut batch_data, 1, -2.0);
            let mut cache = BatchStreamCache::new(
                &batch_data[..2 * stride],
                2,
                [0.0; 3],
                &model_math::IDENTITY,
            );
            let mut streams = Vec::new();
            let mut rem = 64 * 1024u64;
            let runs = cache.subdraws(
                &batch_data[..2 * stride],
                0,
                true,
                &[5.0],
                16,
                &mut streams,
                &mut rem,
            );
            assert_eq!(runs.len(), 2, "batch [9,2] must split around entity@5");
            assert!((runs[0].sort_depth - 9.0).abs() < 1e-3);
            assert!((runs[1].sort_depth - 2.0).abs() < 1e-3);

            // Tie case: batch [9, 5, 2] with entity@5 splits into [9, 5] (depth 7) and [2] (depth 2).
            write_inst(&mut batch_data, 0, -9.0);
            write_inst(&mut batch_data, 1, -5.0);
            write_inst(&mut batch_data, 2, -2.0);
            let mut cache2 = BatchStreamCache::new(&batch_data, 3, [0.0; 3], &model_math::IDENTITY);
            let runs2 = cache2.subdraws(&batch_data, 0, true, &[5.0], 16, &mut streams, &mut rem);
            assert_eq!(runs2.len(), 2);
            assert!(runs2[0].sort_depth > 5.0 && runs2[1].sort_depth < 5.0);
        }

        // 5. Shared Model3D/Scene3D GPU asset cache & Sleep target release without advance.
        {
            let mut s = Scene::with_size(200.0, 200.0);
            assert!(
                s.models
                    .shared_gpu_assets()
                    .ptr_eq(&s.scene3d.shared_gpu_assets()),
                "Model3dTable and Scene3dTable must share one GPU asset cache"
            );
            s.register_script_bytecode(
                1,
                "sleep.luau",
                compile_luau(
                    r#"
                    return function(scene)
                        local m = Mesh3D.box(1, 1, 1)
                        scene:spawn(m)
                        return {}
                    end
                    "#,
                ),
            );
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            s.apply_command_buffer(&b.finish()).expect("apply");
            let _ = s.step(0.016);
            {
                let mut w = s.scene3d.entry(Scene3dId(0)).unwrap().world.borrow_mut();
                w.meshes[0].gpu_uploaded = true;
                w.evicted_gpu_mesh_ids.push(99);
            }
            assert!(s.set_sleep(ObjectRef::Id(1), true));
            {
                let w = s.scene3d.entry(Scene3dId(0)).unwrap().world.borrow();
                assert!(
                    !w.meshes[0].gpu_uploaded,
                    "set_sleep must release targets immediately"
                );
                assert!(w.evicted_gpu_mesh_ids.is_empty());
            }
        }

        // 6. Linear RGB conversion for packed Color, u16 index buffers, limit checks,
        //    batch revision tracking, named morph target lookup, pixelRatio, and deterministic clock.
        {
            // Minimal GLB with mesh.extras.targetNames = ["Blink", "Smile"] and 2 morph targets.
            let mut bin = Vec::new();
            for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
                bin.extend_from_slice(&f.to_le_bytes());
            }
            for f in [0.0f32, 0.1, 0.0, 0.0, 0.1, 0.0, 0.0, 0.1, 0.0] {
                bin.extend_from_slice(&f.to_le_bytes());
            }
            for f in [0.0f32, 0.2, 0.0, 0.0, 0.2, 0.0, 0.0, 0.2, 0.0] {
                bin.extend_from_slice(&f.to_le_bytes());
            }
            let json_str = format!(
                r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}},{{"buffer":0,"byteOffset":36,"byteLength":36}},{{"buffer":0,"byteOffset":72,"byteLength":36}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}},{{"bufferView":1,"componentType":5126,"count":3,"type":"VEC3","min":[0,0.1,0],"max":[0,0.1,0]}},{{"bufferView":2,"componentType":5126,"count":3,"type":"VEC3","min":[0,0.2,0],"max":[0,0.2,0]}}],"meshes":[{{"extras":{{"targetNames":["Blink","Smile"]}},"primitives":[{{"attributes":{{"POSITION":0}},"targets":[{{"POSITION":1}},{{"POSITION":2}}]}}]}}],"nodes":[{{"mesh":0}}],"scenes":[{{"nodes":[0]}}],"scene":0}}"#,
                bin.len()
            );
            let mut json = json_str.into_bytes();
            while json.len() % 4 != 0 {
                json.push(b' ');
            }
            let total_len = 12 + 8 + json.len() + 8 + bin.len();
            let mut glb = Vec::with_capacity(total_len);
            glb.extend_from_slice(b"glTF");
            glb.extend_from_slice(&2u32.to_le_bytes());
            glb.extend_from_slice(&(total_len as u32).to_le_bytes());
            glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
            glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
            glb.extend_from_slice(&json);
            glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
            glb.extend_from_slice(&0x004E_4942u32.to_le_bytes());
            glb.extend_from_slice(&bin);

            let luau = r#"
                return function(scene)
                    -- u16 6-byte triangle (auto) + 12-byte quad (u16 explicit & auto)
                    local idxTri = buffer.create(6)
                    buffer.writeu16(idxTri, 0, 0)
                    buffer.writeu16(idxTri, 2, 1)
                    buffer.writeu16(idxTri, 4, 2)
                    local mTri = Mesh3D.fromData({
                        positions = { vector.create(0,0,0), vector.create(1,0,0), vector.create(0,1,0) },
                        indices = idxTri,
                        colors = { Color.rgba(128, 128, 128, 128), Color.rgba(255, 255, 255, 255), Color.rgba(0, 0, 0, 255) },
                    })
                    local idxQuad = buffer.create(12)
                    buffer.writeu16(idxQuad, 0, 0)
                    buffer.writeu16(idxQuad, 2, 1)
                    buffer.writeu16(idxQuad, 4, 2)
                    buffer.writeu16(idxQuad, 6, 0)
                    buffer.writeu16(idxQuad, 8, 2)
                    buffer.writeu16(idxQuad, 10, 3)
                    local mQuad = Mesh3D.fromData({
                        positions = { vector.create(0,0,0), vector.create(1,0,0), vector.create(1,1,0), vector.create(0,1,0) },
                        indices = idxQuad,
                        indexFormat = "u16",
                    })
                    local badFmtOk = pcall(function()
                        Mesh3D.fromData({
                            positions = { vector.create(0,0,0), vector.create(1,0,0), vector.create(0,1,0) },
                            indices = idxTri,
                            indexFormat = "u8",
                        })
                    end)
                    assert(not badFmtOk, "unknown indexFormat must error")

                    -- Packed Color -> linear RGB in entity tint & batch setColor
                    local e1 = scene:spawn(mTri, { tint = Color.rgba(128, 128, 128, 128) })
                    local e2 = scene:spawn(mQuad, { tint = vector.create(0.5, 0.5, 0.5) })
                    local batch = scene:spawnBatch(mTri, 4)
                    batch:setColor(0, Color.rgba(128, 128, 128, 128))
                    batch:setColor(1, vector.create(0.5, 0.5, 0.5))

                    -- Named morph target lookup
                    local face = scene:spawn(scene:model("face.glb"))
                    face:setMorphWeight("Smile", 0.75)

                    -- Deterministic fixed clock
                    scene:emit("clock", os.time())
                    scene:emit("pr", scene.pixelRatio)

                    return {
                        resize = function(self, w, h)
                            scene:emit("pr_resize", scene.pixelRatio)
                        end,
                    }
                end
            "#;
            let mut s = Scene::with_size(200.0, 200.0);
            s.scene3d.set_deterministic_seed(Some(12345));
            s.register_model3d_asset(5, "face.glb", &glb)
                .expect("face glb");
            s.register_script_bytecode(1, "r10.luau", compile_luau(luau));
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            s.apply_command_buffer(&b.finish()).expect("apply");
            let rep = s.step(0.016);
            assert!(
                s.scene3d.entry(Scene3dId(0)).unwrap().last_error.is_none(),
                "r10 script error: {:?}",
                s.scene3d.entry(Scene3dId(0)).unwrap().last_error
            );
            // Fixed clock must equal 1_700_000_000.
            assert!(rep.script_events.iter().any(|ev| {
                ev.name == "clock" && ev.payload == ScriptEventPayload::Number(1_700_000_000.0)
            }));
            {
                let w = s.scene3d.entry(Scene3dId(0)).unwrap().world.borrow();
                // Mesh 0: 3-index u16 triangle, vertex 0 color converted sRGB 128/255 -> ~0.21586 linear, alpha ~0.50196.
                assert_eq!(w.meshes[0].mesh.indices, vec![0, 1, 2]);
                let vc0 = w.meshes[0].mesh.vertices[0].color;
                assert!(
                    (vc0[0] - 0.21586).abs() < 0.005,
                    "vertex color r must be linear: {vc0:?}"
                );
                assert!(
                    (vc0[3] - (128.0 / 255.0)).abs() < 0.005,
                    "vertex color a must stay linear: {vc0:?}"
                );
                // Mesh 1: 6-index u16 quad widened to u32.
                assert_eq!(w.meshes[1].mesh.indices, vec![0, 1, 2, 0, 2, 3]);
                // Entity 0 (packed Color) linear ~0.21586; Entity 1 (explicit Vector) stays 0.5.
                assert!(
                    (w.tint[0][0] - 0.21586).abs() < 0.005,
                    "entity packed tint must be linear: {:?}",
                    w.tint[0]
                );
                assert!((w.tint[0][3] - (128.0 / 255.0)).abs() < 0.005);
                assert!(
                    (w.tint[1][0] - 0.5).abs() < 1e-5,
                    "explicit vector tint stays linear: {:?}",
                    w.tint[1]
                );
                // Batch 0 instance 0 color linear ~0.21586, instance 1 color stays 0.5; revision > 1.
                let b0 = &w.batches[0];
                assert!(b0.revision > 1 && b0.gpu_batch_id != 0);
                let i0_r = f32::from_le_bytes(b0.data[48..52].try_into().unwrap());
                let i0_a = f32::from_le_bytes(b0.data[60..64].try_into().unwrap());
                let i1_r = f32::from_le_bytes(b0.data[80 + 48..80 + 52].try_into().unwrap());
                assert!(
                    (i0_r - 0.21586).abs() < 0.005,
                    "batch packed color must be linear: {i0_r}"
                );
                assert!((i0_a - (128.0 / 255.0)).abs() < 0.005);
                assert!((i1_r - 0.5).abs() < 1e-5);
                // Entity 2 (face.glb): named morph "Smile" preserved by name and evaluated per mesh.
                let morphs = &w.anim_state[2]
                    .as_ref()
                    .expect("anim state")
                    .morph_overrides;
                assert!(
                    morphs.iter().any(|ov| matches!(
                        ov,
                        nux_model3d::MorphWeightOverride::Named(n, wt)
                            if n == "Smile" && (*wt - 0.75).abs() < 1e-5
                    )),
                    "named morph target 'Smile' must be retained per-mesh: {morphs:?}"
                );
            }
            // Display scale propagation updates pixelRatio and schedules resize callback on next step.
            assert!(s.set_pixel_ratio(2.0));
            assert!(s.scene3d.has_pending_pixel_ratio_resize(&s.tree));
            let rep2 = s.step(0.0);
            assert!(!s.scene3d.has_pending_pixel_ratio_resize(&s.tree));
            assert!(
                rep2.script_events.iter().any(|ev| {
                    ev.name == "pr_resize" && ev.payload == ScriptEventPayload::Number(2.0)
                }),
                "set_pixel_ratio(2.0) must propagate pixelRatio=2 to controller resize: {:?}",
                rep2.script_events
            );
        }
    }

    #[test]
    fn round11_regressions_failed_capture_release_per_mesh_morphs_bounded_slots_and_uninit_draw() {
        // 1. Failing controller releases pointer capture so subsequent mouse ID 0 clicks reach UI.
        {
            let luau = r#"
                return function(scene)
                    return {
                        failNow = false,
                        pointerDown = function(self, ev)
                            ev:consume()
                            self.failNow = true
                        end,
                        advance = function(self, dt)
                            if self.failNow then
                                error("capture boom")
                            end
                            return true
                        end,
                    }
                end
            "#;
            let mut s = Scene::with_size(200.0, 200.0);
            s.register_script_bytecode(1, "cap_fail.luau", compile_luau(luau));
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0);
            b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0);
            b.create(3, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            s.apply_command_buffer(&b.finish()).expect("apply");
            let _ = s.step(0.0);

            let down = s.pointer_down_with_id(50.0, 50.0, 0);
            assert!(down.script_captured.is_some());
            assert!(s.scene3d.is_captured_pointer(0));

            // Controller fails in advance while holding pointer 0 capture -> capture MUST release!
            let _ = s.step(0.016);
            assert!(s.scene3d.entry(Scene3dId(0)).unwrap().init_failed);
            assert!(
                !s.scene3d.is_captured_pointer(0),
                "controller failure must release active pointer captures immediately"
            );
            let _ = s.pointer_up_with_id(50.0, 50.0, 0);
            assert!(!s.scene3d.is_captured_pointer(0));
        }

        // 2. Per-mesh named morph overrides resolve independently when two meshes in one GLB
        //    have reversed morph target orders (Mesh 0: ["Blink", "Smile"], Mesh 1: ["Smile", "Blink"]).
        {
            let mut bin = Vec::new();
            for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
                bin.extend_from_slice(&f.to_le_bytes());
            }
            for f in [0.0f32, 0.1, 0.0, 0.0, 0.1, 0.0, 0.0, 0.1, 0.0] {
                bin.extend_from_slice(&f.to_le_bytes());
            }
            for f in [0.0f32, 0.2, 0.0, 0.0, 0.2, 0.0, 0.0, 0.2, 0.0] {
                bin.extend_from_slice(&f.to_le_bytes());
            }
            let json_str = format!(
                r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}},{{"buffer":0,"byteOffset":36,"byteLength":36}},{{"buffer":0,"byteOffset":72,"byteLength":36}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}},{{"bufferView":1,"componentType":5126,"count":3,"type":"VEC3","min":[0,0.1,0],"max":[0,0.1,0]}},{{"bufferView":2,"componentType":5126,"count":3,"type":"VEC3","min":[0,0.2,0],"max":[0,0.2,0]}}],"meshes":[{{"extras":{{"targetNames":["Blink","Smile"]}},"primitives":[{{"attributes":{{"POSITION":0}},"targets":[{{"POSITION":1}},{{"POSITION":2}}]}}]}},{{"extras":{{"targetNames":["Smile","Blink"]}},"primitives":[{{"attributes":{{"POSITION":0}},"targets":[{{"POSITION":1}},{{"POSITION":2}}]}}]}}],"nodes":[{{"mesh":0}},{{"mesh":1}}],"scenes":[{{"nodes":[0,1]}}],"scene":0}}"#,
                bin.len()
            );
            let mut json = json_str.into_bytes();
            while json.len() % 4 != 0 {
                json.push(b' ');
            }
            let total_len = 12 + 8 + json.len() + 8 + bin.len();
            let mut glb = Vec::with_capacity(total_len);
            glb.extend_from_slice(b"glTF");
            glb.extend_from_slice(&2u32.to_le_bytes());
            glb.extend_from_slice(&(total_len as u32).to_le_bytes());
            glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
            glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
            glb.extend_from_slice(&json);
            glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
            glb.extend_from_slice(&0x004E_4942u32.to_le_bytes());
            glb.extend_from_slice(&bin);
            let model = nux_model3d::read(&glb).expect("two-mesh glb");
            let pose = nux_model3d::evaluate_with_morph_overrides(
                &model,
                None,
                0.0,
                &[],
                &[nux_model3d::MorphWeightOverride::Named(
                    "Smile".to_owned(),
                    0.8,
                )],
            );
            assert_eq!(pose.weights.len(), 2);
            assert!(
                (pose.weights[0][0] - 0.0).abs() < 1e-5 && (pose.weights[0][1] - 0.8).abs() < 1e-5,
                "mesh 0 Smile is index 1: {:?}",
                pose.weights[0]
            );
            assert!(
                (pose.weights[1][0] - 0.8).abs() < 1e-5 && (pose.weights[1][1] - 0.0).abs() < 1e-5,
                "mesh 1 Smile is index 0: {:?}",
                pose.weights[1]
            );
        }

        // 3. Entity3D.setMaterial bounds invalid numeric slots and excessive unresolved string slots,
        //    and uninitialized/init-failed scenes skip rendering cleanly.
        {
            let luau_slots = r#"
                return function(scene)
                    local m = Mesh3D.box(1, 1, 1)
                    local e = scene:spawn(m)
                    local mat = scene:material("mat.wgsl")
                    for i = 0, 500 do
                        e:setMaterial(mat, i)
                        e:setMaterial(mat, "slot_" .. tostring(i))
                    end
                    return {}
                end
            "#;
            let mut s = Scene::with_size(200.0, 200.0);
            s.scene3d
                .sync_shader_asset(crate::shader::RegisteredShaderAsset {
                    asset_id: 3,
                    name: "mat.wgsl".to_owned(),
                    artifact_bytes: std::sync::Arc::from([]),
                    provenance: None,
                    interface: nux_render_api::ShaderInterface {
                        hook_kind: nux_render_api::ShaderHookKind::Material3d,
                        geometry: nux_render_api::ShaderGeometryKind::Quad,
                        reads: nux_render_api::ShaderReadFlags::default(),
                        material_flags: nux_render_api::Material3dFlags::default(),
                        ubo_size: 0,
                        fields: Vec::new(),
                        textures: Vec::new(),
                        passes: Vec::new(),
                    },
                });
            s.register_script_bytecode(1, "slots.luau", compile_luau(luau_slots));
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            let batch_bytes = b.finish();
            s.apply_command_buffer(&batch_bytes).expect("apply");
            let _ = s.step(0.0);
            let w = s.scene3d.entry(Scene3dId(0)).unwrap().world.borrow();
            assert!(
                w.slot_materials[0].is_empty() && w.named_slot_materials[0].is_empty(),
                "procedural mesh must not accumulate unbounded slot overrides"
            );

            // Init-failed scene must not draw.
            let mut sf = Scene::with_size(200.0, 200.0);
            sf.register_script_bytecode(
                1,
                "init_fail.luau",
                compile_luau(
                    "return function(scene) scene:spawn(Mesh3D.box(1,1,1)); error('init boom') end",
                ),
            );
            sf.apply_command_buffer(&batch_bytes).expect("apply");
            let _ = sf.step(0.0);
            assert!(!sf.scene3d.entry(Scene3dId(0)).unwrap().initialized);
            let mut factory = nux_render_api::RecordingFactory::new();
            let mut renderer = factory.make_renderer();
            let drew = sf.scene3d.draw_scene3d(
                Scene3dId(0),
                Mat2D::identity(),
                200.0,
                200.0,
                1.0,
                &sf.models,
                &sf.shaders,
                &sf.videos,
                &mut renderer,
                &mut factory,
            );
            assert!(!drew, "init-failed Scene3D must not render partial world");
        }
    }

    #[test]
    fn round12_regressions_init_queues_sleep_capture_shader_hook_payload_kind_dt_and_slot0() {
        use crate::script::{PROP_SCRIPT_INPUT_MATERIAL3D_ASSET_ID, TYPE_SCRIPT_INPUT_MATERIAL3D};

        // 1. Failed initial update discards init events/audio so late-asset retry does not duplicate them.
        {
            let mut s = Scene::with_size(200.0, 200.0);
            s.register_script_bytecode(
                1,
                "retry_emit.luau",
                compile_luau(
                    r#"return function(scene)
                        return {
                            init = function(self)
                                scene:emit("started")
                            end,
                            update = function(self)
                                local m = scene:model("late.glb")
                                scene:spawn(m)
                            end,
                        }
                    end"#,
                ),
            );
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            s.apply_command_buffer(&b.finish()).expect("apply");
            let r1 = s.step(0.016);
            assert!(
                r1.script_events.is_empty(),
                "failed initial update must discard queued init events before retry"
            );
            s.register_model3d_asset(10, "late.glb", &minimal_test_glb())
                .expect("register late model");
            let r2 = s.step(0.016);
            assert_eq!(
                r2.script_events.len(),
                1,
                "retry must emit 'started' exactly once"
            );
            assert_eq!(r2.script_events[0].name, "started");
        }

        // 2. Sleeping parent releases active Scene3D pointer capture so release does not fire pointerUp.
        {
            let mut s = Scene::with_size(200.0, 200.0);
            s.register_script_bytecode(
                1,
                "sleep_cap.luau",
                compile_luau(
                    r#"return function(scene)
                        return {
                            pointerDown = function(self, ev)
                                ev:consume()
                            end,
                            pointerUp = function(self, ev)
                                scene:emit("released")
                            end,
                        }
                    end"#,
                ),
            );
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0);
            b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0);
            b.create(3, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            s.apply_command_buffer(&b.finish()).expect("apply");
            let _ = s.step(0.0);
            let down = s.pointer_down_with_id(50.0, 50.0, 7);
            assert!(down.script_captured.is_some());
            assert!(s.scene3d.is_captured_pointer(7));
            assert!(s.set_sleep(ObjectRef::Id(1), true));
            assert!(
                !s.scene3d.is_captured_pointer(7),
                "sleeping parent must release active Scene3D pointer capture"
            );
            let _ = s.pointer_up_with_id(50.0, 50.0, 7);
            assert!(
                s.scene3d.take_pending_events().is_empty(),
                "sleeping Scene3D must not receive pointerUp after capture release"
            );
        }

        // 3. Non-Material3d shader on a bound Material3d input defers and recovers when replaced.
        {
            let make_shader = |hook_kind| crate::shader::RegisteredShaderAsset {
                asset_id: 3,
                name: "mat.wgsl".to_owned(),
                artifact_bytes: std::sync::Arc::from([]),
                provenance: None,
                interface: nux_render_api::ShaderInterface {
                    hook_kind,
                    geometry: nux_render_api::ShaderGeometryKind::Quad,
                    reads: nux_render_api::ShaderReadFlags {
                        uses_time: true,
                        ..Default::default()
                    },
                    material_flags: nux_render_api::Material3dFlags::default(),
                    ubo_size: 0,
                    fields: Vec::new(),
                    textures: Vec::new(),
                    passes: Vec::new(),
                },
            };
            let mut s = Scene::with_size(200.0, 200.0);
            s.register_model3d_asset(4, "abc.glb", &minimal_test_glb())
                .expect("model");
            s.register_script_bytecode(
                1,
                "mat_hook.luau",
                compile_luau(
                    r#"return function(scene)
                        return {
                            init = function(self)
                                assert(self.mat ~= nil)
                                local e = scene:spawn(scene:model("abc.glb"))
                                e:setMaterial(self.mat, 0)
                                local b = scene:spawnBatch(Mesh3D.box(1,1,1), 4, { material = self.mat })
                                b:setCount(1)
                            end,
                        }
                    end"#,
                ),
            );
            s.scene3d
                .sync_shader_asset(make_shader(nux_render_api::ShaderHookKind::Surface));
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            b.create(
                3,
                TYPE_SCRIPT_INPUT_MATERIAL3D,
                Some(ObjectRef::Id(2)),
                None,
            );
            b.set_text(ObjectRef::Id(3), PROP_COMPONENT_NAME, "mat");
            b.set_unsigned(ObjectRef::Id(3), PROP_SCRIPT_INPUT_MATERIAL3D_ASSET_ID, 3);
            s.apply_command_buffer(&b.finish()).expect("apply");
            let _ = s.step(0.016);
            let e0 = s.scene3d.entry(Scene3dId(0)).unwrap();
            assert!(
                !e0.initialized && !e0.init_failed,
                "incompatible Surface shader must defer initialization instead of failing permanently"
            );

            // Replace with compatible Material3d shader: controller initializes cleanly,
            // slot 0 on material-less GLB resolves as time-dependent, and timeScale=0 dirties render.
            s.scene3d
                .sync_shader_asset(make_shader(nux_render_api::ShaderHookKind::Material3d));
            let _ = s.step(0.016);
            let e1 = s.scene3d.entry(Scene3dId(0)).unwrap();
            assert!(e1.initialized && !e1.init_failed);
            {
                let mut w = e1.world.borrow_mut();
                assert!(
                    w.has_time_dependent_material(),
                    "slot 0 override on material-less GLB must resolve in has_time_dependent_material"
                );
                // Hide the entity so only the batch remains: its empty/non-instanced shader
                // falls back to static PBR and must NOT report time-dependent scheduling.
                w.visible[0] = false;
                assert!(
                    !w.has_time_dependent_material(),
                    "batch with non-instanced time shader must not keep scene ticking"
                );
                w.dirty_render = false;
            }
            let mut b_ts = NxcbBuilder::new();
            b_ts.set_number(ObjectRef::Id(2), PROP_SCENE3D_TIME_SCALE, 0.0);
            s.apply_command_buffer(&b_ts.finish()).expect("timeScale=0");
            assert!(
                s.scene3d
                    .entry(Scene3dId(0))
                    .unwrap()
                    .world
                    .borrow()
                    .dirty_render,
                "setting timeScale=0 must invalidate retained rendering"
            );
        }

        // 4. Declared Scene3dEventSlot payloadKind rejects mismatched payloads.
        {
            let mut s = Scene::with_size(200.0, 200.0);
            s.register_script_bytecode(
                1,
                "payload_kind.luau",
                compile_luau(
                    r#"return function(scene)
                        return {
                            init = function(self)
                                scene:emit("score", "oops")
                                scene:emit("score", 42)
                            end,
                        }
                    end"#,
                ),
            );
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            b.create(3, TYPE_SCENE3D_EVENT_SLOT, Some(ObjectRef::Id(2)), None);
            b.set_text(ObjectRef::Id(3), PROP_COMPONENT_NAME, "score");
            b.set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_EVENT_PAYLOAD_KIND, 1);
            s.apply_command_buffer(&b.finish()).expect("apply");
            let r = s.step(0.0);
            assert_eq!(
                r.script_events.len(),
                1,
                "mismatched string payload must be dropped"
            );
            assert_eq!(r.script_events[0].name, "score");
            assert_eq!(r.script_events[0].payload, ScriptEventPayload::Number(42.0));
            assert!(s.scene3d.entry(Scene3dId(0)).unwrap().last_error.is_some());
        }

        // 5. Resize combined with pausing controller observes current frame dt == 0.0.
        {
            let mut s = Scene::with_size(200.0, 200.0);
            s.register_script_bytecode(
                1,
                "resize_dt.luau",
                compile_luau(
                    r#"return function(scene)
                        return {
                            advance = function(self, dt)
                                return true
                            end,
                            resize = function(self, w, h)
                                scene:emit("resized_dt", scene.dt)
                            end,
                        }
                    end"#,
                ),
            );
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 100.0);
            b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 100.0);
            b.create(3, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            s.apply_command_buffer(&b.finish()).expect("apply");
            let _ = s.step(0.05);
            let mut b2 = NxcbBuilder::new();
            b2.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 160.0);
            b2.set_bool(ObjectRef::Id(3), PROP_SCENE3D_PAUSED, true);
            s.apply_command_buffer(&b2.finish()).expect("resize+pause");
            let r = s.step(0.016);
            assert_eq!(r.script_events.len(), 1);
            assert_eq!(r.script_events[0].name, "resized_dt");
            assert_eq!(
                r.script_events[0].payload,
                ScriptEventPayload::Number(0.0),
                "resize callback on paused step must observe scene.dt == 0.0"
            );
        }
    }

    #[test]
    fn round13_regressions_sibling_interleave_detached_material_sleep_resize_and_image_rename() {
        use nux_render_api::{RenderImage, RenderImageSizeState};

        struct DummyImg {
            w: u32,
            size: RenderImageSizeState,
        }
        impl DummyImg {
            fn new(w: u32) -> Rc<dyn RenderImage> {
                Rc::new(Self {
                    w,
                    size: RenderImageSizeState::default(),
                })
            }
        }
        impl RenderImage for DummyImg {
            fn image_size_state(&self) -> &RenderImageSizeState {
                &self.size
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
            fn retain_image(&self) -> Rc<dyn RenderImage> {
                Self::new(self.w)
            }
            fn width(&self) -> u32 {
                self.w
            }
            fn height(&self) -> u32 {
                self.w
            }
            fn image_identity(&self) -> usize {
                self.w as usize
            }
        }

        // 1. Sibling transparent primitives within one instanced model batch interleave cleanly (10, 9, 4, 3).
        {
            let mut batch_data = Vec::new();
            let push_inst = |out: &mut Vec<u8>, z: f32| {
                let rec: [f32; 20] = [
                    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, z, 1.0, 1.0, 1.0, 1.0,
                    0.0, 0.0, 0.0, 0.0,
                ];
                for f in rec {
                    out.extend_from_slice(&f.to_le_bytes());
                }
            };
            push_inst(&mut batch_data, -10.0);
            push_inst(&mut batch_data, -4.0);
            let view = model_math::IDENTITY;
            let mut prim_a = BatchStreamCache::new(&batch_data, 2, [0.0, 0.0, 0.0], &view); // depths 10, 4
            let mut prim_b = BatchStreamCache::new(&batch_data, 2, [0.0, 0.0, 1.0], &view); // depths 9, 3
            let mut tagged = vec![(10.0f32, 1u32), (4.0, 1), (9.0, 2), (3.0, 2)];
            tagged.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            let mut streams = Vec::new();
            let mut rem = 1024 * 1024u64;
            let subs_a = prim_a.subdraws_tagged(
                &batch_data,
                0,
                true,
                &tagged,
                1,
                16,
                &mut streams,
                &mut rem,
            );
            let subs_b = prim_b.subdraws_tagged(
                &batch_data,
                0,
                true,
                &tagged,
                2,
                16,
                &mut streams,
                &mut rem,
            );
            assert_eq!(
                subs_a.len(),
                2,
                "prim A must split around prim B at depth 9"
            );
            assert_eq!(
                subs_b.len(),
                2,
                "prim B must split around prim A at depth 4"
            );
            let mut depths: Vec<f32> = subs_a
                .iter()
                .chain(subs_b.iter())
                .map(|s| s.sort_depth)
                .collect();
            depths.sort_by(|a, b| b.total_cmp(a));
            assert_eq!(depths, vec![10.0, 9.0, 4.0, 3.0]);
        }

        // 2. Detached Material3D (replaced by Surface shader) restores primitive alpha/culling defaults.
        {
            let make_shader = |hook_kind, alpha_mode| crate::shader::RegisteredShaderAsset {
                asset_id: 7,
                name: "swap.wgsl".to_owned(),
                artifact_bytes: std::sync::Arc::from([]),
                provenance: None,
                interface: nux_render_api::ShaderInterface {
                    hook_kind,
                    geometry: nux_render_api::ShaderGeometryKind::Quad,
                    reads: nux_render_api::ShaderReadFlags::default(),
                    material_flags: nux_render_api::Material3dFlags {
                        alpha_mode,
                        double_sided: true,
                        ..Default::default()
                    },
                    ubo_size: 0,
                    fields: Vec::new(),
                    textures: Vec::new(),
                    passes: Vec::new(),
                },
            };
            let mut tbl = Scene3dTable::new();
            tbl.sync_shader_asset(make_shader(nux_render_api::ShaderHookKind::Material3d, 0));
            let sid = tbl.alloc_scene3d(NodeIdx(1), None);
            let mh = tbl
                .entry(sid)
                .unwrap()
                .world
                .borrow_mut()
                .create_material(&ScriptAssetRef::Id(7))
                .expect("create material");
            assert!(
                tbl.entry(sid)
                    .unwrap()
                    .world
                    .borrow()
                    .material_renderable(mh)
            );
            // Replace with Surface hook -> detached (`shader_asset_id == u32::MAX`).
            tbl.sync_shader_asset(make_shader(nux_render_api::ShaderHookKind::Surface, 0));
            let w = tbl.entry(sid).unwrap().world.borrow();
            assert!(!w.material_renderable(mh));
            let (am, ds, _) = resolve_material_flags(&w, Some(mh.slot as usize), 2, false, 0.5);
            assert_eq!(am, 2, "detached material must restore primitive blend mode");
            assert!(!ds, "detached material must restore primitive culling");
        }

        // 3. Sleeping Scene3D controller skips resize in refresh_layout and post-layout step until woken.
        {
            let mut s = Scene::with_size(200.0, 200.0);
            s.register_script_bytecode(
                1,
                "sleep_resize.luau",
                compile_luau(
                    r#"return function(scene)
                        return {
                            resize = function(self, w, h)
                                scene:emit("resized", w)
                            end,
                        }
                    end"#,
                ),
            );
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 100.0);
            b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 100.0);
            b.create(3, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            s.apply_command_buffer(&b.finish()).expect("apply");
            let _ = s.step(0.0);
            assert!(s.set_sleep(ObjectRef::Id(1), true));
            let mut b2 = NxcbBuilder::new();
            b2.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 180.0);
            s.apply_command_buffer(&b2.finish())
                .expect("resize while asleep");
            s.refresh_layout();
            let r_asleep = s.step(0.016);
            assert!(
                r_asleep.script_events.is_empty(),
                "sleeping Scene3D must not fire resize callbacks while asleep"
            );
            assert!(s.set_sleep(ObjectRef::Id(1), false));
            let r_awake = s.step(0.016);
            assert_eq!(
                r_awake.script_events.len(),
                1,
                "deferred resize must fire on wake"
            );
            assert_eq!(
                r_awake.script_events[0].payload,
                ScriptEventPayload::Number(180.0)
            );
        }

        // 4. Renaming an image asset ID removes superseded name aliases in Scene3D and ScriptTable.
        {
            let mut s = Scene::with_size(200.0, 200.0);
            let img1 = DummyImg::new(16);
            let img2 = DummyImg::new(32);
            s.register_named_image(50, "old.png", Rc::clone(&img1));
            assert!(
                s.scene3d
                    .registry
                    .borrow()
                    .resolve_image(&ScriptAssetRef::Name("old.png".to_owned()))
                    .is_some()
            );
            s.register_named_image(50, "new.png", Rc::clone(&img2));
            let reg = s.scene3d.registry.borrow();
            assert!(
                reg.resolve_image(&ScriptAssetRef::Name("old.png".to_owned()))
                    .is_none(),
                "renamed image asset ID must remove stale name alias"
            );
            assert_eq!(
                reg.resolve_image(&ScriptAssetRef::Name("new.png".to_owned()))
                    .map(|i| i.width()),
                Some(32)
            );
            assert_eq!(
                reg.resolve_image(&ScriptAssetRef::Id(50))
                    .map(|i| i.width()),
                Some(32)
            );
        }
    }

    #[test]
    fn round14_regressions() {
        use crate::motion::{
            PROP_ANIM_DURATION, PROP_ANIM_FPS, PROP_KEYED_OBJECT_ID, PROP_KEYED_PROPERTY_KEY,
            PROP_KEYFRAME_DOUBLE_VALUE, PROP_KEYFRAME_FRAME, TYPE_KEYED_OBJECT,
            TYPE_KEYED_PROPERTY, TYPE_KEYFRAME_DOUBLE, TYPE_LINEAR_ANIMATION,
        };
        use crate::scene::TYPE_LAYOUT_COMPONENT;
        use crate::script::{
            PROP_COMPONENT_NAME, PROP_CUSTOM_NUMBER_VALUE, PROP_CUSTOM_TRIGGER_VALUE,
            PROP_SCRIPT_INPUT_MATERIAL3D_ASSET_ID, PROP_SCRIPT_INPUT_MODEL3D_ASSET_ID,
            TYPE_SCRIPT_INPUT_MATERIAL3D, TYPE_SCRIPT_INPUT_MODEL3D, TYPE_SCRIPT_INPUT_NUMBER,
            TYPE_SCRIPT_INPUT_TRIGGER,
        };
        use crate::scroll::{
            PROP_DRAG_DIRECTION, PROP_SCROLL_INTERACTIVE, PROP_SCROLL_THRESHOLD,
            TYPE_SCROLL_CONSTRAINT,
        };
        use nux_kernels::css_layout::keys as css_keys;

        // 1. Multitouch: second finger captured by Scene3D preserves first finger's active scroll drag.
        {
            let mut s = Scene::with_size(200.0, 200.0);
            s.register_script_bytecode(
                1,
                "cap_p2.luau",
                compile_luau(
                    r#"return function(scene)
                        return {
                            pointerDown = function(self, ev)
                                if ev.id == 2 then
                                    return true
                                end
                                return false
                            end,
                        }
                    end"#,
                ),
            );
            let mut b = NxcbBuilder::new();
            // Scrollable viewport (200x100) containing tall content (200x400) with Scene3D inside.
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0);
            b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 100.0);
            b.create(3, TYPE_SCROLL_CONSTRAINT, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(3), PROP_DRAG_DIRECTION, 1); // vertical
            b.set_bool(ObjectRef::Id(3), PROP_SCROLL_INTERACTIVE, true);
            b.set_number(ObjectRef::Id(3), PROP_SCROLL_THRESHOLD, 4.0);
            b.create(4, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None);
            b.create(5, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(4)), None);
            b.set_unsigned(ObjectRef::Id(5), css_keys::WIDTH_KIND, 1);
            b.set_number(ObjectRef::Id(5), css_keys::WIDTH_KIND + 1, 200.0);
            b.set_unsigned(ObjectRef::Id(5), css_keys::HEIGHT_KIND, 1);
            b.set_number(ObjectRef::Id(5), css_keys::HEIGHT_KIND + 1, 400.0);
            b.create(6, TYPE_SCENE3D, Some(ObjectRef::Id(4)), None);
            b.set_unsigned(ObjectRef::Id(6), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            s.apply_command_buffer(&b.finish()).expect("apply");
            // 4. Eager init layout solve must already synchronize scroll extents (`max_scroll_y == 300`).
            s.refresh_layout();
            let scroll_node = s.resolve_ref(ObjectRef::Id(1)).expect("scroll box");
            let sid = s.scrolls.scroll_for_node(scroll_node).expect("scroll id");
            assert!(
                (s.scrolls.scroll(sid).unwrap().max_scroll_y() - 300.0).abs() < 1e-3,
                "eager Scene3D init solve must sync scroll extents before advance"
            );

            // Finger 1 starts scrolling.
            let d1 = s.pointer_down_with_id(50.0, 80.0, 1);
            assert!(d1.script_captured.is_none());
            let m1 = s.pointer_move_with_id(50.0, 40.0, 0.016, 1);
            assert!(m1.scroll_active.is_some());
            assert!(s.scrolls.scroll(sid).unwrap().active_drag);

            // Finger 2 touches Scene3D and is captured exclusively.
            let d2 = s.pointer_down_with_id(100.0, 50.0, 2);
            assert!(d2.script_captured.is_some());
            assert!(
                s.scrolls.scroll(sid).unwrap().active_drag,
                "finger 2 capture must not disturb finger 1 active scroll"
            );

            // Finger 2 moves & releases, then finger 1 moves & releases.
            let _ = s.pointer_move_with_id(110.0, 55.0, 0.016, 2);
            let _ = s.pointer_up_with_id(110.0, 55.0, 2);
            let m1b = s.pointer_move_with_id(50.0, 20.0, 0.016, 1);
            assert!(m1b.scroll_active.is_some());
            let _ = s.pointer_up_with_id(50.0, 20.0, 1);
            assert!(
                !s.scrolls.scroll(sid).unwrap().active_drag,
                "releasing finger 1 must clear scroll active_drag for inertia/bounce-back"
            );
        }

        // 2. Sleeping Scene3D defers init/events/audio until woken.
        {
            let mut s = Scene::with_size(300.0, 200.0);
            s.register_script_bytecode(
                1,
                "sleep_init.luau",
                compile_luau(
                    r#"return function(scene)
                        return {
                            init = function(self)
                                scene:emit("boot", scene.width)
                                scene:audio("chime"):play()
                            end,
                        }
                    end"#,
                ),
            );
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 240.0);
            b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 160.0);
            b.create(3, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            b.sleep(true, &[ObjectRef::Id(1)]);
            s.apply_command_buffer(&b.finish()).expect("apply");
            let rep_asleep = s.step(0.016);
            assert!(
                rep_asleep.script_events.is_empty(),
                "sleeping Scene3D must not run init or emit events"
            );
            assert!(
                rep_asleep.audio_commands.is_empty(),
                "sleeping Scene3D must not queue audio commands"
            );
            assert!(s.set_sleep(ObjectRef::Id(1), false));
            let rep_awake = s.step(0.016);
            assert_eq!(rep_awake.script_events.len(), 1);
            assert_eq!(rep_awake.script_events[0].name, "boot");
            assert_eq!(
                rep_awake.script_events[0].payload,
                ScriptEventPayload::Number(240.0)
            );
            assert_eq!(rep_awake.audio_commands.len(), 1);
        }

        // 3. `apply_linear_animation_at` settles reactive `update(self)` without running `advance`.
        {
            let mut s = Scene::with_size(200.0, 200.0);
            s.register_script_bytecode(
                1,
                "anim_seek.luau",
                compile_luau(
                    r#"return function(scene)
                        local e = scene:spawn(Mesh3D.box(1, 1, 1))
                        local adv_count = 0
                        return {
                            update = function(self)
                                e:setPosition(self.level or 0, adv_count, 0)
                                scene:emit("updated", self.level or 0)
                            end,
                            advance = function(self, dt)
                                adv_count = adv_count + 1
                                e:setPosition(self.level or 0, adv_count, 0)
                                return false
                            end,
                        }
                    end"#,
                ),
            );
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            b.create(3, TYPE_SCRIPT_INPUT_NUMBER, Some(ObjectRef::Id(2)), None);
            b.set_text(ObjectRef::Id(3), PROP_COMPONENT_NAME, "level");
            b.set_number(ObjectRef::Id(3), PROP_CUSTOM_NUMBER_VALUE, 1.0);
            // LinearAnimation over 1s (60fps) keying ScriptInputNumber(3).value: 1.0 -> 150.0.
            b.create(10, TYPE_LINEAR_ANIMATION, None, None);
            b.set_unsigned(ObjectRef::Id(10), PROP_ANIM_FPS, 60);
            b.set_unsigned(ObjectRef::Id(10), PROP_ANIM_DURATION, 60);
            b.create(11, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(10)), None);
            b.set_unsigned(ObjectRef::Id(11), PROP_KEYED_OBJECT_ID, 0);
            b.create(12, TYPE_KEYED_PROPERTY, Some(ObjectRef::Id(11)), None);
            b.set_unsigned(
                ObjectRef::Id(12),
                PROP_KEYED_PROPERTY_KEY,
                u32::from(PROP_CUSTOM_NUMBER_VALUE),
            );
            b.create(13, TYPE_KEYFRAME_DOUBLE, Some(ObjectRef::Id(12)), None);
            b.set_unsigned(ObjectRef::Id(13), PROP_KEYFRAME_FRAME, 0);
            b.set_number(ObjectRef::Id(13), PROP_KEYFRAME_DOUBLE_VALUE, 1.0);
            b.create(14, TYPE_KEYFRAME_DOUBLE, Some(ObjectRef::Id(12)), None);
            b.set_unsigned(ObjectRef::Id(14), PROP_KEYFRAME_FRAME, 60);
            b.set_number(ObjectRef::Id(14), PROP_KEYFRAME_DOUBLE_VALUE, 150.0);
            s.apply_command_buffer(&b.finish()).expect("apply");
            let _ = s.step(0.0); // consume initial events + settle advance

            assert!(s.apply_linear_animation_at(10, &[3], 1.0));
            let s3_node = s.resolve_ref(ObjectRef::Id(2)).unwrap();
            let s3_id = Scene3dId(s.tree.payload(s3_node));
            assert!(
                !s.scene3d.entries[s3_id.as_usize()].inputs_dirty,
                "animation seek must settle Scene3D inputs_dirty immediately"
            );
            let pos = s.scene3d.entries[s3_id.as_usize()].world.borrow().local_pos[0];
            assert!(
                (pos[0] - 150.0).abs() < 1e-3,
                "entity position must reflect sought input immediately, got {:?}",
                pos
            );
            // `adv_count` was 1 from the initial `step(0.0)`; seeking must NOT replay `advance`.
            assert!(
                (pos[1] - 1.0).abs() < 1e-3,
                "seek must NOT replay per-frame advance (expected adv_count == 1), got {:?}",
                pos
            );
        }

        // 5, 8, 9. Trigger rename preserves controller fn; duplicate-name rename restores surviving
        // value; clearing an input wakes an idle advance-only controller.
        {
            let mut s = Scene::with_size(200.0, 200.0);
            s.register_script_bytecode(
                1,
                "inputs_edge.luau",
                compile_luau(
                    r#"return function(scene)
                        return {
                            ping = function(self)
                                scene:emit("pong", self.level or -1)
                            end,
                            advance = function(self, dt)
                                scene:emit("adv", self.level or -1)
                                return false
                            end,
                        }
                    end"#,
                ),
            );
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            b.create(3, TYPE_SCRIPT_INPUT_TRIGGER, Some(ObjectRef::Id(2)), None);
            b.set_text(ObjectRef::Id(3), PROP_COMPONENT_NAME, "ping");
            b.create(4, TYPE_SCRIPT_INPUT_NUMBER, Some(ObjectRef::Id(2)), None);
            b.set_text(ObjectRef::Id(4), PROP_COMPONENT_NAME, "level");
            b.set_number(ObjectRef::Id(4), PROP_CUSTOM_NUMBER_VALUE, 1.0);
            b.create(5, TYPE_SCRIPT_INPUT_NUMBER, Some(ObjectRef::Id(2)), None);
            b.set_text(ObjectRef::Id(5), PROP_COMPONENT_NAME, "level");
            b.set_number(ObjectRef::Id(5), PROP_CUSTOM_NUMBER_VALUE, 2.0);
            s.apply_command_buffer(&b.finish()).expect("apply");
            let init_rep = s.step(0.016);
            assert!(
                init_rep
                    .script_events
                    .iter()
                    .any(|e| e.name == "adv" && e.payload == ScriptEventPayload::Number(2.0))
            );

            // Rename duplicate slot 5 away -> surviving slot 4 (level = 1) must be restored!
            assert!(s.set_driver_text(ObjectRef::Id(5), PROP_COMPONENT_NAME, "other"));
            let dup_rep = s.step(0.016);
            assert!(
                dup_rep
                    .script_events
                    .iter()
                    .any(|e| e.name == "adv" && e.payload == ScriptEventPayload::Number(1.0)),
                "renaming duplicate input must restore surviving slot's value (1.0), got {:?}",
                dup_rep.script_events
            );

            // Clear slot 4's name -> idle advance controller must wake and observe nil (-1)!
            assert!(s.set_driver_text(ObjectRef::Id(4), PROP_COMPONENT_NAME, ""));
            let clear_rep = s.step(0.016);
            assert!(
                clear_rep
                    .script_events
                    .iter()
                    .any(|e| e.name == "adv" && e.payload == ScriptEventPayload::Number(-1.0)),
                "clearing an input name must wake idle advance controller, got {:?}",
                clear_rep.script_events
            );

            // Rename trigger slot 3 away and back -> trigger function `ping` must still work!
            assert!(s.set_driver_text(ObjectRef::Id(3), PROP_COMPONENT_NAME, ""));
            assert!(s.set_driver_text(ObjectRef::Id(3), PROP_COMPONENT_NAME, "ping"));
            assert!(s.set_driver_unsigned(ObjectRef::Id(3), PROP_CUSTOM_TRIGGER_VALUE, 1));
            let trig_rep = s.step(0.016);
            assert!(
                trig_rep.script_events.iter().any(|e| e.name == "pong"),
                "renaming trigger away and back must preserve controller function, got {:?}",
                trig_rep.script_events
            );
        }

        // 6 & 7. Model and Material3D shader asset renames re-resolve named inputs and detach stale named materials.
        {
            let mut s = Scene::with_size(200.0, 200.0);
            let glb = minimal_test_glb();
            assert!(s.register_model3d_asset(7, "old.glb", &glb).is_ok());
            let mat_iface = nux_render_api::ShaderInterface {
                hook_kind: nux_render_api::ShaderHookKind::Material3d,
                geometry: nux_render_api::ShaderGeometryKind::Quad,
                reads: nux_render_api::ShaderReadFlags::default(),
                material_flags: nux_render_api::Material3dFlags::default(),
                ubo_size: 0,
                fields: Vec::new(),
                textures: Vec::new(),
                passes: Vec::new(),
            };
            s.scene3d
                .sync_shader_asset(crate::shader::RegisteredShaderAsset {
                    asset_id: 9,
                    name: "old.wgsl".to_owned(),
                    interface: mat_iface.clone(),
                    artifact_bytes: std::sync::Arc::from([]),
                    provenance: None,
                });
            s.register_script_bytecode(
                1,
                "rename_assets.luau",
                compile_luau(
                    r#"return function(scene)
                        local owned_by_name = scene:material("old.wgsl")
                        return {
                            update = function(self)
                                scene:emit("model_named", self.m_named ~= nil)
                                scene:emit("model_id", self.m_id ~= nil)
                                scene:emit("mat_named", self.s_named ~= nil)
                                scene:emit("mat_id", self.s_id ~= nil)
                            end,
                        }
                    end"#,
                ),
            );
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            b.create(3, TYPE_SCRIPT_INPUT_MODEL3D, Some(ObjectRef::Id(2)), None);
            b.set_text(ObjectRef::Id(3), PROP_COMPONENT_NAME, "m_named");
            b.set_asset(
                ObjectRef::Id(3),
                PROP_SCRIPT_INPUT_MODEL3D_ASSET_ID,
                "old.glb",
            );
            b.create(4, TYPE_SCRIPT_INPUT_MODEL3D, Some(ObjectRef::Id(2)), None);
            b.set_text(ObjectRef::Id(4), PROP_COMPONENT_NAME, "m_id");
            b.set_unsigned(ObjectRef::Id(4), PROP_SCRIPT_INPUT_MODEL3D_ASSET_ID, 7);
            b.create(
                5,
                TYPE_SCRIPT_INPUT_MATERIAL3D,
                Some(ObjectRef::Id(2)),
                None,
            );
            b.set_text(ObjectRef::Id(5), PROP_COMPONENT_NAME, "s_named");
            b.set_asset(
                ObjectRef::Id(5),
                PROP_SCRIPT_INPUT_MATERIAL3D_ASSET_ID,
                "old.wgsl",
            );
            b.create(
                6,
                TYPE_SCRIPT_INPUT_MATERIAL3D,
                Some(ObjectRef::Id(2)),
                None,
            );
            b.set_text(ObjectRef::Id(6), PROP_COMPONENT_NAME, "s_id");
            b.set_unsigned(ObjectRef::Id(6), PROP_SCRIPT_INPUT_MATERIAL3D_ASSET_ID, 9);
            s.apply_command_buffer(&b.finish()).expect("apply");
            let _ = s.step(0.016);

            // Rename asset 7 (`old.glb` -> `new.glb`) and asset 9 (`old.wgsl` -> `new.wgsl`).
            assert!(s.register_model3d_asset(7, "new.glb", &glb).is_ok());
            s.scene3d
                .sync_shader_asset(crate::shader::RegisteredShaderAsset {
                    asset_id: 9,
                    name: "new.wgsl".to_owned(),
                    interface: mat_iface,
                    artifact_bytes: std::sync::Arc::from([]),
                    provenance: None,
                });
            let rep = s.step(0.016);
            let by_name = |n: &str| {
                rep.script_events
                    .iter()
                    .rfind(|e| e.name == n)
                    .map(|e| e.payload.clone())
            };
            assert_eq!(
                by_name("model_named"),
                Some(ScriptEventPayload::Bool(false))
            );
            assert_eq!(by_name("model_id"), Some(ScriptEventPayload::Bool(true)));
            assert_eq!(by_name("mat_named"), Some(ScriptEventPayload::Bool(false)));
            assert_eq!(by_name("mat_id"), Some(ScriptEventPayload::Bool(true)));

            // Verify script-created named material `scene:material("old.wgsl")` was detached,
            // while ID-bound material `s_id` stayed attached to asset 9.
            let s3_node = s.resolve_ref(ObjectRef::Id(2)).unwrap();
            let s3_id = Scene3dId(s.tree.payload(s3_node));
            let w = s.scene3d.entries[s3_id.as_usize()].world.borrow();
            let named_mat = w
                .materials
                .iter()
                .find(|m| m.alive && m.shader_ref == ScriptAssetRef::Name("old.wgsl".to_owned()))
                .expect("script-created named material still alive");
            assert_eq!(
                named_mat.shader_asset_id,
                u32::MAX,
                "name-bound material must detach when its shader alias disappears"
            );
            let id_mat = w
                .materials
                .iter()
                .find(|m| m.alive && m.shader_ref == ScriptAssetRef::Id(9))
                .expect("id-bound material still alive");
            assert_eq!(id_mat.shader_asset_id, 9);
        }
    }

    #[test]
    fn round15_regressions() {
        use crate::scene::TYPE_LAYOUT_COMPONENT;
        use crate::script::{
            PROP_COMPONENT_NAME, PROP_CUSTOM_TRIGGER_VALUE, PROP_SCRIPT_INPUT_VIDEO_ASSET_ID,
            TYPE_SCRIPT_INPUT_TRIGGER, TYPE_SCRIPT_INPUT_VIDEO,
        };
        use nux_kernels::css_layout::keys as css_keys;

        // 1. Failing pointerMove / wheel / trigger callback stops the controller and releases captures.
        {
            let mut s = Scene::with_size(200.0, 200.0);
            s.register_script_bytecode(
                1,
                "fail_move.luau",
                compile_luau(
                    r#"return function(scene)
                        return {
                            pointerDown = function(self, ev) return true end,
                            pointerMove = function(self, ev) error("boom_move") end,
                            advance = function(self, dt)
                                scene:emit("should_not_run")
                                return true
                            end,
                        }
                    end"#,
                ),
            );
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0);
            b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0);
            b.create(3, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            s.apply_command_buffer(&b.finish()).expect("apply");
            let _ = s.step(0.0);

            let down = s.pointer_down_with_id(50.0, 50.0, 5);
            assert!(down.script_captured.is_some());
            assert!(s.scene3d.is_captured_pointer(5));

            let mv = s.pointer_move_with_id(60.0, 60.0, 0.016, 5);
            assert!(
                mv.script_captured.is_none(),
                "failed pointerMove must release capture immediately"
            );
            assert!(!s.scene3d.is_captured_pointer(5));
            let s3_id = Scene3dId(s.tree.payload(s.resolve_ref(ObjectRef::Id(3)).unwrap()));
            assert!(s.scene3d.entries[s3_id.as_usize()].init_failed);
            assert!(!s.scene3d.effective_owes_time(s3_id, &s.tree));
            let rep = s.step(0.016);
            assert!(rep.script_events.is_empty());
        }
        {
            let mut s = Scene::with_size(200.0, 200.0);
            s.register_script_bytecode(
                1,
                "fail_trig.luau",
                compile_luau(
                    r#"return function(scene)
                        return {
                            pointerDown = function(self, ev) return true end,
                            boom = function(self) error("boom_trig") end,
                        }
                    end"#,
                ),
            );
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0);
            b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0);
            b.create(3, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            b.create(4, TYPE_SCRIPT_INPUT_TRIGGER, Some(ObjectRef::Id(3)), None);
            b.set_text(ObjectRef::Id(4), PROP_COMPONENT_NAME, "boom");
            s.apply_command_buffer(&b.finish()).expect("apply");
            let _ = s.step(0.0);
            let _ = s.pointer_down_with_id(50.0, 50.0, 6);
            assert!(s.scene3d.is_captured_pointer(6));
            assert!(s.set_driver_unsigned(ObjectRef::Id(4), PROP_CUSTOM_TRIGGER_VALUE, 1));
            assert!(
                !s.scene3d.is_captured_pointer(6),
                "failed trigger must release active captures and stop controller"
            );
            let s3_id = Scene3dId(s.tree.payload(s.resolve_ref(ObjectRef::Id(3)).unwrap()));
            assert!(s.scene3d.entries[s3_id.as_usize()].init_failed);
        }

        // 2. Host entity tag length is strictly bounded at both `spawn` and `setTag`.
        {
            let mut s = Scene::with_size(200.0, 200.0);
            s.register_script_bytecode(
                1,
                "tag_cap.luau",
                compile_luau(
                    r#"return function(scene)
                        local big = string.rep("x", 1024)
                        local ok_spawn = pcall(function()
                            scene:spawn(Mesh3D.box(1, 1, 1), { tag = big })
                        end)
                        local e = scene:spawn(Mesh3D.box(1, 1, 1), { tag = "ok" })
                        local ok_set = pcall(function()
                            e:setTag(big)
                        end)
                        scene:emit("spawn_ok", ok_spawn)
                        scene:emit("set_ok", ok_set)
                        scene:emit("tag", e:tag())
                        return {}
                    end"#,
                ),
            );
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            s.apply_command_buffer(&b.finish()).expect("apply");
            let rep = s.step(0.0);
            let by_name = |n: &str| {
                rep.script_events
                    .iter()
                    .find(|e| e.name == n)
                    .map(|e| e.payload.clone())
            };
            assert_eq!(by_name("spawn_ok"), Some(ScriptEventPayload::Bool(false)));
            assert_eq!(by_name("set_ok"), Some(ScriptEventPayload::Bool(false)));
            assert_eq!(
                by_name("tag"),
                Some(ScriptEventPayload::String("ok".to_owned()))
            );
            let s3_id = Scene3dId(s.tree.payload(s.resolve_ref(ObjectRef::Id(2)).unwrap()));
            assert_eq!(
                s.scene3d.entries[s3_id.as_usize()]
                    .world
                    .borrow()
                    .alive
                    .iter()
                    .filter(|&&a| a)
                    .count(),
                1,
                "failed spawn with oversized tag must destroy entity without leaking"
            );
        }

        // 3. Name-bound controllers detach when their script ID is renamed (both unchanged & changed bytecode),
        //    while explicit numeric ID bindings are preserved.
        {
            let mut s = Scene::with_size(200.0, 200.0);
            let bc1 = compile_luau(r#"return function(scene) scene:emit("v1"); return {} end"#);
            let bc2 = compile_luau(r#"return function(scene) scene:emit("v2"); return {} end"#);
            s.register_script_bytecode(7, "old.luau", bc1.clone());
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_asset(ObjectRef::Id(2), PROP_SCENE3D_SCRIPT_ASSET_ID, "old.luau");
            b.create(3, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, 7);
            s.apply_command_buffer(&b.finish()).expect("apply");
            let _ = s.step(0.0);

            let named_id = Scene3dId(s.tree.payload(s.resolve_ref(ObjectRef::Id(2)).unwrap()));
            let num_id = Scene3dId(s.tree.payload(s.resolve_ref(ObjectRef::Id(3)).unwrap()));
            assert_eq!(s.scene3d.entries[named_id.as_usize()].script_asset_id, 7);
            assert!(s.scene3d.entries[named_id.as_usize()].initialized);

            // Rename script 7 with unchanged bytecode -> named entry detaches, numeric entry stays live.
            s.register_script_bytecode(7, "new.luau", bc1);
            assert_eq!(
                s.scene3d.entries[named_id.as_usize()].script_asset_id,
                u32::MAX,
                "name-bound controller must detach when its script alias is renamed away"
            );
            assert!(!s.scene3d.entries[named_id.as_usize()].initialized);
            assert_eq!(s.scene3d.entries[num_id.as_usize()].script_asset_id, 7);
            assert!(s.scene3d.entries[num_id.as_usize()].initialized);

            // Re-register script 7 with CHANGED bytecode under `new.luau` -> named entry stays detached,
            // numeric entry reloads with `v2`.
            s.register_script_bytecode(7, "new.luau", bc2);
            let rep = s.step(0.0);
            assert_eq!(
                s.scene3d.entries[named_id.as_usize()].script_asset_id,
                u32::MAX
            );
            assert_eq!(rep.script_events.len(), 1);
            assert_eq!(rep.script_events[0].name, "v2");
            assert_eq!(rep.script_events[0].object, Some(ObjectRef::Id(3)));
        }

        // 4. Unrendered declared video input does not dirty Scene3D surface on frame delivery.
        {
            let mut s = Scene::with_size(200.0, 200.0);
            s.register_script_bytecode(
                1,
                "unused_vid.luau",
                compile_luau(r#"return function(scene) return {} end"#),
            );
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            b.create(3, TYPE_SCRIPT_INPUT_VIDEO, Some(ObjectRef::Id(2)), None);
            b.set_text(ObjectRef::Id(3), PROP_COMPONENT_NAME, "bg");
            b.set_asset(
                ObjectRef::Id(3),
                PROP_SCRIPT_INPUT_VIDEO_ASSET_ID,
                "clip.mp4",
            );
            s.apply_command_buffer(&b.finish()).expect("apply");
            let _ = s.step(0.0);

            let s3_id = Scene3dId(s.tree.payload(s.resolve_ref(ObjectRef::Id(2)).unwrap()));
            let vid = *s.scene3d.entries[s3_id.as_usize()]
                .slot_videos
                .get("bg")
                .expect("hidden video allocated");
            s.scene3d.entries[s3_id.as_usize()]
                .world
                .borrow_mut()
                .dirty_render = false;
            s.scene3d.mark_video_dirty(vid);
            assert!(
                !s.scene3d.entries[s3_id.as_usize()]
                    .world
                    .borrow()
                    .dirty_render,
                "unrendered video input must not dirty Scene3D surface"
            );
            // Once recorded in `last_video_frames` (rendered), frame updates DO dirty the surface.
            s.scene3d.entries[s3_id.as_usize()]
                .last_video_frames
                .insert(vid, (None, 0));
            s.scene3d.mark_video_dirty(vid);
            assert!(
                s.scene3d.entries[s3_id.as_usize()]
                    .world
                    .borrow()
                    .dirty_render,
                "actively rendered video must dirty Scene3D surface"
            );
        }

        // 6. `update_mesh_positions` validates all positions before mutating any vertex.
        {
            let mut tbl = Scene3dTable::new();
            let sid = tbl.alloc_scene3d(NodeIdx(1), None);
            let mut w = tbl.entry(sid).unwrap().world.borrow_mut();
            let (bm, bounds) = nux_model3d::primitive::build_plane(1.0, 1.0, 1, 1);
            let mh = w
                .alloc_procedural_mesh(bm, bounds, true)
                .expect("alloc mesh");
            let orig_v0 = w.meshes[mh.slot as usize].mesh.vertices[0].position;
            let orig_rev = w.meshes[mh.slot as usize].revision;
            let err = w.update_mesh_positions(
                mh,
                &[
                    [9.0, 9.0, 9.0],
                    [1.0, 0.0, 0.0],
                    [1.0, f32::NAN, 0.0],
                    [0.0, 1.0, 0.0],
                ],
                false,
            );
            assert!(err.is_err());
            assert_eq!(
                w.meshes[mh.slot as usize].mesh.vertices[0].position, orig_v0,
                "non-finite later vertex must not leave earlier vertices mutated"
            );
            assert_eq!(w.meshes[mh.slot as usize].revision, orig_rev);
        }
    }

    #[test]
    fn round16_regressions() {
        use nux_render_api::{RenderImage, RenderImageSizeState};

        // 1. Directional shadow VP includes detached shadow receivers in `[near, far]` while keeping XY tight on casters.
        {
            // Unit box at y=5 above a floor at y=0 under downward light [0, -1, 0].
            let vp = compute_directional_shadow_vp_from_bounds(
                [-0.5, 4.5, -0.5],
                [0.5, 5.5, 0.5],
                true,
                [-10.0, -0.1, -10.0],
                [10.0, 0.0, 10.0],
                true,
                [0.0, -1.0, 0.0],
            );
            let box_clip = model_math::transform_point(&vp, [0.0, 5.0, 0.0]);
            let floor_clip = model_math::transform_point(&vp, [0.0, 0.0, 0.0]);
            assert!(
                box_clip[2] > 0.0 && box_clip[2] < 1.0,
                "caster must project inside [0, 1] light-space depth, got {:?}",
                box_clip
            );
            assert!(
                floor_clip[2] > box_clip[2] && floor_clip[2] < 1.0,
                "detached receiver floor must project behind caster inside (0, 1), got {:?}",
                floor_clip
            );
        }

        // 3. O(1) image alias tracking: unchanged replay is no-op; rename clears old alias cleanly.
        {
            struct TinyImg(u32, RenderImageSizeState);
            impl RenderImage for TinyImg {
                fn image_size_state(&self) -> &RenderImageSizeState {
                    &self.1
                }
                fn as_any(&self) -> &dyn std::any::Any {
                    self
                }
                fn retain_image(&self) -> Rc<dyn RenderImage> {
                    Rc::new(TinyImg(self.0, RenderImageSizeState::default()))
                }
                fn width(&self) -> u32 {
                    self.0
                }
                fn height(&self) -> u32 {
                    self.0
                }
                fn image_identity(&self) -> usize {
                    self.0 as usize
                }
            }
            let mut tbl = Scene3dTable::new();
            let a: Rc<dyn RenderImage> = Rc::new(TinyImg(10, RenderImageSizeState::default()));
            let b_img: Rc<dyn RenderImage> = Rc::new(TinyImg(20, RenderImageSizeState::default()));
            assert!(!tbl.register_image_asset_with_id(7, Some("a.png".to_owned()), Rc::clone(&a)));
            // Unchanged replay returns false cleanly.
            assert!(!tbl.register_image_asset_with_id(7, Some("a.png".to_owned()), Rc::clone(&a)));
            // Rename ID 7 -> "b.png" evicts "a.png" in O(1).
            let _ =
                tbl.register_image_asset_with_id(7, Some("b.png".to_owned()), Rc::clone(&b_img));
            let reg = tbl.registry.borrow();
            assert!(
                reg.resolve_image(&ScriptAssetRef::Name("a.png".to_owned()))
                    .is_none()
            );
            assert_eq!(
                reg.resolve_image(&ScriptAssetRef::Name("b.png".to_owned()))
                    .map(|i| i.width()),
                Some(20)
            );
        }
    }

    #[test]
    fn round17_regressions() {
        use crate::player::{
            EngineDriver, EngineDriverRound, EngineFile, EngineOrderedReport, EnginePlayerEvent,
            EnginePointerEvent, EngineStepInput, EngineWriter,
        };
        use crate::scene::{PROP_NODE_X, TYPE_LAYOUT_COMPONENT};
        use crate::script::{
            PROP_COMPONENT_NAME, PROP_SCRIPT_INPUT_MODEL3D_ASSET_ID, TYPE_SCRIPT_INPUT_MODEL3D,
        };
        use nux_kernels::css_layout::keys as css_keys;

        // 1. Rebinding a live Model3d input to an unresolved asset defers reactive update
        //    instead of writing `nil` and crashing `self.hero:clips()`, then resumes when it arrives.
        {
            let mut s = Scene::with_size(200.0, 200.0);
            let glb = minimal_test_glb();
            assert!(s.register_model3d_asset(1, "heroA.glb", &glb).is_ok());
            s.register_script_bytecode(
                1,
                "defer_rebind.luau",
                compile_luau(
                    r#"return function(scene)
                        return {
                            update = function(self)
                                local clips = self.hero:clips()
                                scene:emit("hero_ok", #clips)
                            end,
                        }
                    end"#,
                ),
            );
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            b.create(3, TYPE_SCRIPT_INPUT_MODEL3D, Some(ObjectRef::Id(2)), None);
            b.set_text(ObjectRef::Id(3), PROP_COMPONENT_NAME, "hero");
            b.set_asset(
                ObjectRef::Id(3),
                PROP_SCRIPT_INPUT_MODEL3D_ASSET_ID,
                "heroA.glb",
            );
            s.apply_command_buffer(&b.finish()).expect("apply");
            let init_rep = s.step(0.0);
            assert_eq!(init_rep.script_events.len(), 1);
            assert_eq!(init_rep.script_events[0].name, "hero_ok");

            // Rebind `hero` to not-yet-registered `heroB.glb`: must NOT fail controller!
            let mut b2 = NxcbBuilder::new();
            b2.set_asset(
                ObjectRef::Id(3),
                PROP_SCRIPT_INPUT_MODEL3D_ASSET_ID,
                "heroB.glb",
            );
            s.apply_command_buffer(&b2.finish()).expect("rebind");
            let wait_rep = s.step(0.016);
            let s3_id = Scene3dId(s.tree.payload(s.resolve_ref(ObjectRef::Id(2)).unwrap()));
            assert!(
                !s.scene3d.entries[s3_id.as_usize()].init_failed,
                "rebind to unresolved model must defer instead of failing controller"
            );
            assert!(wait_rep.script_events.is_empty());

            // Once `heroB.glb` arrives, reactive update resumes with valid handle!
            assert!(s.register_model3d_asset(2, "heroB.glb", &glb).is_ok());
            let resumed_rep = s.step(0.016);
            assert!(!s.scene3d.entries[s3_id.as_usize()].init_failed);
            assert_eq!(resumed_rep.script_events.len(), 1);
            assert_eq!(resumed_rep.script_events[0].name, "hero_ok");
        }

        // 3 & 8. EnginePlayer prepares `scene.dt` BEFORE pointer dispatch AND merges Scene3D settle stats.
        {
            let mut player = EngineFile::new_empty(200.0, 200.0)
                .expect("empty")
                .instantiate(0)
                .expect("instantiate");
            player.scene.register_script_bytecode(
                1,
                "dt_and_settle.luau",
                compile_luau(
                    r#"return function(scene)
                        return {
                            pointerDown = function(self, ev)
                                scene:emit("ptr_dt", scene.dt)
                                return true
                            end,
                            advance = function(self, dt)
                                return true
                            end,
                        }
                    end"#,
                ),
            );
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0);
            b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0);
            b.create(3, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            player.apply_command_buffer(&b.finish()).expect("apply");

            struct PauseDriver;
            impl EngineDriver for PauseDriver {
                fn drive(
                    &mut self,
                    round: EngineDriverRound<'_>,
                    writer: &mut EngineWriter<'_>,
                ) -> Result<(), String> {
                    if round.events.iter().any(|ev| {
                        matches!(ev, EnginePlayerEvent::ScriptEvent(se) if se.name == "ptr_dt")
                    }) {
                        writer.set_bool(ObjectRef::Id(3), PROP_SCENE3D_PAUSED, true);
                    }
                    Ok(())
                }
            }
            player.set_driver(Some(Box::new(PauseDriver)));
            let _ = player.step(&EngineStepInput {
                dt: 0.1,
                ..Default::default()
            });
            // Zero-duration step with pointerDown: `scene.dt` must be 0.0 (not stale 0.1),
            // AND driver pausing Scene3D in settle round must update `advance.scene3d.owes_time == false`.
            let out = player
                .step(&EngineStepInput {
                    dt: 0.0,
                    pointer_events: vec![EnginePointerEvent::Down {
                        x: 50.0,
                        y: 50.0,
                        pointer_id: 1,
                    }],
                    ..Default::default()
                })
                .expect("step");
            assert_eq!(
                out.script_events.first().map(|e| &e.payload),
                Some(&ScriptEventPayload::Number(0.0)),
                "pointer callback in dt=0 step must observe scene.dt == 0.0"
            );
            assert!(!out.owes_time);
            assert!(
                !out.advance.scene3d.owes_time,
                "driver settle pausing Scene3D must clear advance.scene3d.owes_time"
            );
        }

        // 4. Sleeping a captured Scene3D and canvas node delivers `pointerCancel` before dropping capture.
        {
            let mut s = Scene::with_size(200.0, 200.0);
            s.register_script_bytecode(
                1,
                "sleep_cancel.luau",
                compile_luau(
                    r#"return function(scene)
                        local dragging = false
                        return {
                            pointerDown = function(self, ev)
                                dragging = true
                                return true
                            end,
                            pointerCancel = function(self, ev)
                                dragging = false
                                scene:emit("canceled", true)
                            end,
                            pointerUp = function(self, ev)
                                scene:emit("still_dragging", dragging)
                            end,
                        }
                    end"#,
                ),
            );
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0);
            b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0);
            b.create(3, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            s.apply_command_buffer(&b.finish()).expect("apply");
            let _ = s.step(0.0);

            assert!(
                s.pointer_down_with_id(50.0, 50.0, 11)
                    .script_captured
                    .is_some()
            );
            assert!(s.set_sleep(ObjectRef::Id(1), true));
            assert!(!s.scene3d.is_captured_pointer(11));
            let rep = s.step(0.0);
            assert!(
                rep.script_events.iter().any(|e| e.name == "canceled"),
                "sleeping captured Scene3D must deliver pointerCancel, got {:?}",
                rep.script_events
            );
        }

        // 7. Motion reports produced by `set_reduce_motion(true)` stay ahead of later Scene3D pointer events.
        {
            use crate::motion::{
                PROP_PROP_TRANSITION_DURATION, PROP_PROP_TRANSITION_END_EVENT,
                PROP_PROP_TRANSITION_KEY, PROP_PROP_TRANSITION_REDUCIBLE, TYPE_PROPERTY_TRANSITION,
            };
            let mut s = Scene::with_size(200.0, 200.0);
            s.register_script_bytecode(
                1,
                "order_ptr.luau",
                compile_luau(
                    r#"return function(scene)
                        return {
                            pointerDown = function(self, ev)
                                scene:emit("after_rm")
                                return true
                            end,
                        }
                    end"#,
                ),
            );
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.set_number(ObjectRef::Id(1), PROP_NODE_X, 0.0);
            b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0);
            b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0);
            b.create(3, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            b.create(5, TYPE_PROPERTY_TRANSITION, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(
                ObjectRef::Id(5),
                PROP_PROP_TRANSITION_KEY,
                u32::from(PROP_NODE_X),
            );
            b.set_number(ObjectRef::Id(5), PROP_PROP_TRANSITION_DURATION, 1.0);
            b.set_bool(ObjectRef::Id(5), PROP_PROP_TRANSITION_REDUCIBLE, true);
            b.set_text(ObjectRef::Id(5), PROP_PROP_TRANSITION_END_EVENT, "rm_end");
            s.apply_command_buffer(&b.finish()).expect("apply");
            let _ = s.step(0.0);
            // Trigger an active property transition, then snap it with `set_reduce_motion(true)`,
            // then fire a Scene3D pointerDown event BEFORE the next `step`.
            assert!(s.set_driver_number(ObjectRef::Id(1), PROP_NODE_X, 50.0));
            s.set_reduce_motion(true);
            let _ = s.pointer_down_with_id(50.0, 50.0, 15);
            let rep = s.step(0.0);
            let order: Vec<&str> = rep
                .ordered_reports
                .iter()
                .map(|r| match r {
                    EngineOrderedReport::Reported(n) => n.as_str(),
                    EngineOrderedReport::ScriptEvent(ev) => ev.name.as_str(),
                })
                .collect();
            assert_eq!(
                order,
                vec!["rm_end", "after_rm"],
                "set_reduce_motion report must precede later Scene3D pointer event"
            );
        }
    }

    #[test]
    fn round18_regressions() {
        use crate::motion::{
            PROP_PROP_TRANSITION_DURATION, PROP_PROP_TRANSITION_END_EVENT,
            PROP_PROP_TRANSITION_KEY, PROP_PROP_TRANSITION_REDUCIBLE, TYPE_PROPERTY_TRANSITION,
        };
        use crate::player::EngineOrderedReport;
        use crate::scene::{PROP_NODE_X, TYPE_LAYOUT_COMPONENT};
        use crate::script::{
            PROP_COMPONENT_NAME, PROP_CUSTOM_TRIGGER_VALUE, TYPE_SCRIPT_INPUT_TRIGGER,
        };
        use nux_kernels::css_layout::keys as css_keys;

        // 4. Narrow-phase mesh raycasts cache shared animated poses AND enforce
        //    `MAX_SCENE3D_SPATIAL_QUERY_DEFORM_VERTICES` (falling back when exhausted).
        {
            // Minimal morph-target GLB (triangle at z=0 with morph target shifting +0.5 in Y).
            let mut bin = Vec::new();
            for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
                bin.extend_from_slice(&f.to_le_bytes());
            }
            for f in [0.0f32, 0.5, 0.0, 0.0, 0.5, 0.0, 0.0, 0.5, 0.0] {
                bin.extend_from_slice(&f.to_le_bytes());
            }
            let json_str = format!(
                r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}},{{"buffer":0,"byteOffset":36,"byteLength":36}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}},{{"bufferView":1,"componentType":5126,"count":3,"type":"VEC3","min":[0,0.5,0],"max":[0,0.5,0]}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"targets":[{{"POSITION":1}}]}}]}}],"nodes":[{{"mesh":0}}],"scenes":[{{"nodes":[0]}}],"scene":0}}"#,
                bin.len()
            );
            let mut json = json_str.into_bytes();
            while json.len() % 4 != 0 {
                json.push(b' ');
            }
            let total_len = 12 + 8 + json.len() + 8 + bin.len();
            let mut glb = Vec::with_capacity(total_len);
            glb.extend_from_slice(b"glTF");
            glb.extend_from_slice(&2u32.to_le_bytes());
            glb.extend_from_slice(&(total_len as u32).to_le_bytes());
            glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
            glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
            glb.extend_from_slice(&json);
            glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
            glb.extend_from_slice(&0x004E_4942u32.to_le_bytes());
            glb.extend_from_slice(&bin);

            let mut scene = Scene::with_size(200.0, 200.0);
            assert!(scene.register_model3d_asset(1, "morph.glb", &glb).is_ok());
            let reg = Rc::clone(&scene.scene3d.registry);
            let mut w = Scene3dWorld::new(NodeIdx::ROOT, Rc::clone(&reg), Rc::new(Cell::new(1)));
            for i in 0..10 {
                let h = w
                    .spawn_entity(EntityGeometrySource::Model {
                        asset_id: 1,
                        normalize: false,
                    })
                    .unwrap();
                let slot = h.slot as usize;
                w.local_pos[slot] = [0.0, 0.0, -(i as f32) * 2.0];
                w.collider[slot] = ColliderKind::Mesh;
                w.anim_state[slot] = Some(EntityAnimState {
                    morph_overrides: vec![nux_model3d::MorphWeightOverride::Index(0, 1.0)],
                    ..Default::default()
                });
                w.anim_bounds_dirty[slot] = true;
            }
            w.update_world_transforms();
            // Shared deformed pose across 10 clones: ray hits deformed Y in [0.5, 1.5] on all 10!
            let hits = w.raycast_all([0.2, 0.75, 5.0], [0.0, 0.0, -1.0], 50.0, u32::MAX);
            assert_eq!(
                hits.len(),
                10,
                "shared-pose deformed clones should all hit under raycast budget"
            );
            // Exhausted deformation budget must return `Unavailable` without performing deformation.
            let reg_b = reg.borrow();
            let mut cache = CompactKeyHashMap::new();
            let mut remaining = 0usize;
            let world = w.world_matrix[0];
            assert!(matches!(
                w.ray_entity_mesh(
                    0,
                    [0.2, 0.75, 5.0],
                    [0.0, 0.0, -1.0],
                    50.0,
                    &world,
                    &reg_b,
                    &mut cache,
                    &mut remaining,
                ),
                MeshNarrowPhase::Unavailable
            ));
            assert_eq!(remaining, 0);
        }

        // 5. Renaming a trigger input slot transfers its counter without firing the new name.
        {
            let mut s = Scene::with_size(200.0, 200.0);
            s.register_script_bytecode(
                1,
                "trig_rename.luau",
                compile_luau(
                    r#"return function(scene)
                        return {
                            ping = function(self) scene:emit("ping") end,
                            pong = function(self) scene:emit("pong") end,
                        }
                    end"#,
                ),
            );
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            b.create(3, TYPE_SCRIPT_INPUT_TRIGGER, Some(ObjectRef::Id(2)), None);
            b.set_text(ObjectRef::Id(3), PROP_COMPONENT_NAME, "ping");
            s.apply_command_buffer(&b.finish()).expect("apply");
            let _ = s.step(0.0);

            // Real trigger write fires `ping`.
            let mut b_fire = NxcbBuilder::new();
            b_fire.set_unsigned(ObjectRef::Id(3), PROP_CUSTOM_TRIGGER_VALUE, 1);
            s.apply_command_buffer(&b_fire.finish()).expect("fire ping");
            let r1 = s.step(0.0);
            assert_eq!(
                r1.script_events
                    .iter()
                    .map(|e| e.name.as_str())
                    .collect::<Vec<_>>(),
                vec!["ping"]
            );

            // Name-only rename `ping` -> `pong` must NOT spuriously fire `pong`.
            let mut b_ren = NxcbBuilder::new();
            b_ren.set_text(ObjectRef::Id(3), PROP_COMPONENT_NAME, "pong");
            s.apply_command_buffer(&b_ren.finish()).expect("rename");
            let r2 = s.step(0.0);
            assert!(
                r2.script_events.is_empty(),
                "renaming trigger slot must not fire handler, got {:?}",
                r2.script_events
            );

            // Subsequent real trigger write (`2 != 1`) fires `pong`.
            let mut b_fire2 = NxcbBuilder::new();
            b_fire2.set_unsigned(ObjectRef::Id(3), PROP_CUSTOM_TRIGGER_VALUE, 2);
            s.apply_command_buffer(&b_fire2.finish())
                .expect("fire pong");
            let r3 = s.step(0.0);
            assert_eq!(
                r3.script_events
                    .iter()
                    .map(|e| e.name.as_str())
                    .collect::<Vec<_>>(),
                vec!["pong"]
            );
        }

        // 6. Trigger callbacks must not run while the owning Scene3D is asleep;
        //    they defer cleanly until the scene wakes up.
        {
            let mut s = Scene::with_size(200.0, 200.0);
            s.register_script_bytecode(
                1,
                "trig_sleep.luau",
                compile_luau(
                    r#"return function(scene)
                        return {
                            ping = function(self)
                                scene:emit("ping_ran")
                                scene:audio("sfx/beep.wav"):play()
                            end,
                        }
                    end"#,
                ),
            );
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            b.create(3, TYPE_SCRIPT_INPUT_TRIGGER, Some(ObjectRef::Id(2)), None);
            b.set_text(ObjectRef::Id(3), PROP_COMPONENT_NAME, "ping");
            s.apply_command_buffer(&b.finish()).expect("apply");
            let _ = s.step(0.0);

            assert!(s.set_sleep(ObjectRef::Id(1), true));
            let mut b_trig = NxcbBuilder::new();
            b_trig.set_unsigned(ObjectRef::Id(3), PROP_CUSTOM_TRIGGER_VALUE, 1);
            s.apply_command_buffer(&b_trig.finish())
                .expect("trigger while asleep");
            let asleep_rep = s.step(0.016);
            assert!(
                asleep_rep.script_events.is_empty(),
                "sleeping Scene3D must not fire triggers, got {:?}",
                asleep_rep.script_events
            );
            assert!(
                asleep_rep.audio_commands.is_empty(),
                "sleeping Scene3D must not queue audio from triggers"
            );
            assert!(!asleep_rep.owes_time);

            // Waking the scene runs the deferred trigger cleanly.
            assert!(s.set_sleep(ObjectRef::Id(1), false));
            let awake_rep = s.step(0.016);
            assert_eq!(
                awake_rep
                    .script_events
                    .iter()
                    .map(|e| e.name.as_str())
                    .collect::<Vec<_>>(),
                vec!["ping_ran"]
            );
            assert_eq!(awake_rep.audio_commands.len(), 1);
        }

        // 7. Wheel and trigger synchronous emissions precede later `set_reduce_motion(true)` reports.
        {
            let mut s = Scene::with_size(200.0, 200.0);
            s.register_script_bytecode(
                1,
                "wheel_trig_order.luau",
                compile_luau(
                    r#"return function(scene)
                        return {
                            pointerWheel = function(self, ev)
                                scene:emit("wheel_ev")
                                return true
                            end,
                            kick = function(self)
                                scene:emit("trig_ev")
                            end,
                        }
                    end"#,
                ),
            );
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.set_number(ObjectRef::Id(1), PROP_NODE_X, 0.0);
            b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0);
            b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0);
            b.create(3, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            b.create(4, TYPE_SCRIPT_INPUT_TRIGGER, Some(ObjectRef::Id(3)), None);
            b.set_text(ObjectRef::Id(4), PROP_COMPONENT_NAME, "kick");
            b.create(5, TYPE_PROPERTY_TRANSITION, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(
                ObjectRef::Id(5),
                PROP_PROP_TRANSITION_KEY,
                u32::from(PROP_NODE_X),
            );
            b.set_number(ObjectRef::Id(5), PROP_PROP_TRANSITION_DURATION, 1.0);
            b.set_bool(ObjectRef::Id(5), PROP_PROP_TRANSITION_REDUCIBLE, true);
            b.set_text(ObjectRef::Id(5), PROP_PROP_TRANSITION_END_EVENT, "rm_end");
            s.apply_command_buffer(&b.finish()).expect("apply");
            let _ = s.step(0.0);

            assert!(s.set_driver_number(ObjectRef::Id(1), PROP_NODE_X, 50.0));
            assert!(s.scroll_wheel(50.0, 50.0, 0.0, 12.0));
            let mut b_trig = NxcbBuilder::new();
            b_trig.set_unsigned(ObjectRef::Id(4), PROP_CUSTOM_TRIGGER_VALUE, 1);
            s.apply_command_buffer(&b_trig.finish()).expect("kick");
            s.set_reduce_motion(true);
            let rep = s.step(0.0);
            let order: Vec<&str> = rep
                .ordered_reports
                .iter()
                .map(|r| match r {
                    EngineOrderedReport::Reported(n) => n.as_str(),
                    EngineOrderedReport::ScriptEvent(ev) => ev.name.as_str(),
                })
                .collect();
            assert_eq!(
                order,
                vec!["wheel_ev", "trig_ev", "rm_end"],
                "wheel and trigger emissions must precede later set_reduce_motion reports"
            );
        }

        // 8. Batch material without `vs_main_instanced` resolves to PBR fallback BEFORE
        //    computing batch render flags and shadow eligibility.
        {
            let reg = Rc::new(RefCell::new(Scene3dAssetRegistry::default()));
            let mut w = Scene3dWorld::new(NodeIdx::ROOT, Rc::clone(&reg), Rc::new(Cell::new(1)));
            w.materials.push(MaterialInstanceEntry {
                alive: true,
                generation: 1,
                shader_asset_id: 99,
                shader_ref: ScriptAssetRef::Id(99),
                uniform_values: SharedStringMap::new(),
                ubo_bytes: Vec::new(),
                alpha_mode_override: None,
                double_sided_override: None,
                image_bindings: SharedU64Map::new(),
                video_bindings: SharedU64Map::new(),
                shader_flags: Material3dFlags {
                    has_vertex_hook: true,
                    alpha_mode: Material3dFlags::ALPHA_BLEND,
                    double_sided: true,
                    ..Material3dFlags::default()
                },
                uses_time: false,
                supports_instancing: false,
            });
            let mh = Material3dHandle {
                slot: 0,
                generation: 1,
            };
            assert!(w.material_renderable(mh));
            assert!(w.material_renderable_with_gpu(mh, None));
            assert!(
                !w.material_renderable_instanced_with_gpu(mh, None),
                "non-instanced custom Material3D must fall back before batch flag resolution"
            );
            // When resolved for a batch (`mat_slot = None`), masked glTF flags & shadow stay intact!
            let mat_slot = Some(mh)
                .filter(|&m| w.material_renderable_instanced_with_gpu(m, None))
                .map(|m| m.slot as usize);
            assert_eq!(mat_slot, None);
            assert_eq!(
                resolve_material_flags(&w, mat_slot, 1, false, 0.4),
                (1, false, 0.4)
            );
            assert!(!material_has_vertex_hook(&w, mat_slot));
        }
    }

    #[test]
    fn round19_regressions() {
        use crate::motion::{
            PROP_ANIM_DURATION, PROP_ANIM_FPS, PROP_KEYED_OBJECT_ID, PROP_KEYED_PROPERTY_KEY,
            PROP_KEYFRAME_FRAME, PROP_KEYFRAME_UINT_VALUE, PROP_PROP_TRANSITION_DURATION,
            PROP_PROP_TRANSITION_END_EVENT, PROP_PROP_TRANSITION_KEY, TYPE_KEYED_OBJECT,
            TYPE_KEYED_PROPERTY, TYPE_KEYFRAME_UINT, TYPE_LINEAR_ANIMATION,
            TYPE_PROPERTY_TRANSITION,
        };
        use crate::player::{EngineFile, EngineOrderedReport, EngineStepInput};
        use crate::scene::{PROP_NODE_X, PROP_NODE_Y, PROP_ROTATION, TYPE_LAYOUT_COMPONENT};
        use crate::script::{
            PROP_COMPONENT_NAME, PROP_CUSTOM_TRIGGER_VALUE, PROP_SCRIPT_INPUT_VIDEO_ASSET_ID,
            TYPE_SCRIPT_INPUT_TRIGGER, TYPE_SCRIPT_INPUT_VIDEO,
        };
        use nux_kernels::css_layout::keys as css_keys;
        use nux_kernels::math::aabb::Aabb;
        use nux_render_api::{RenderImage, RenderImageSizeState};

        struct StubImg {
            id: usize,
            w: u32,
            h: u32,
            size: RenderImageSizeState,
        }
        impl StubImg {
            fn new(id: usize, w: u32, h: u32) -> Rc<dyn RenderImage> {
                Rc::new(Self {
                    id,
                    w,
                    h,
                    size: RenderImageSizeState::default(),
                })
            }
        }
        impl RenderImage for StubImg {
            fn width(&self) -> u32 {
                self.w
            }
            fn height(&self) -> u32 {
                self.h
            }
            fn image_identity(&self) -> usize {
                self.id
            }
            fn image_size_state(&self) -> &RenderImageSizeState {
                &self.size
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
            fn retain_image(&self) -> Rc<dyn RenderImage> {
                Self::new(self.id, self.w, self.h)
            }
        }

        // 3. Motion transition reports emitted by `motions.advance` precede synchronous
        //    Scene3D trigger writes applied from the same advance step.
        {
            let mut s = Scene::with_size(200.0, 200.0);
            s.register_script_bytecode(
                1,
                "motion_order.luau",
                compile_luau(
                    r#"return function(scene)
                        return {
                            kick = function(self)
                                scene:emit("trig_ev")
                            end,
                        }
                    end"#,
                ),
            );
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.set_number(ObjectRef::Id(1), PROP_NODE_X, 0.0);
            b.create(2, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            b.create(3, TYPE_SCRIPT_INPUT_TRIGGER, Some(ObjectRef::Id(2)), None);
            b.set_text(ObjectRef::Id(3), PROP_COMPONENT_NAME, "kick");
            b.create(4, TYPE_PROPERTY_TRANSITION, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(
                ObjectRef::Id(4),
                PROP_PROP_TRANSITION_KEY,
                u32::from(PROP_NODE_X),
            );
            b.set_number(ObjectRef::Id(4), PROP_PROP_TRANSITION_DURATION, 0.2);
            b.set_text(ObjectRef::Id(4), PROP_PROP_TRANSITION_END_EVENT, "rm_end");
            // LinearAnimation writing trigger=1 at frame 12 (0.2s at 60fps).
            b.create(10, TYPE_LINEAR_ANIMATION, None, None);
            b.set_unsigned(ObjectRef::Id(10), PROP_ANIM_FPS, 60);
            b.set_unsigned(ObjectRef::Id(10), PROP_ANIM_DURATION, 60);
            b.create(11, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(10)), None);
            b.set_unsigned(ObjectRef::Id(11), PROP_KEYED_OBJECT_ID, 0);
            b.create(12, TYPE_KEYED_PROPERTY, Some(ObjectRef::Id(11)), None);
            b.set_unsigned(
                ObjectRef::Id(12),
                PROP_KEYED_PROPERTY_KEY,
                u32::from(PROP_CUSTOM_TRIGGER_VALUE),
            );
            b.create(13, TYPE_KEYFRAME_UINT, Some(ObjectRef::Id(12)), None);
            b.set_unsigned(ObjectRef::Id(13), PROP_KEYFRAME_FRAME, 0);
            b.set_unsigned(ObjectRef::Id(13), PROP_KEYFRAME_UINT_VALUE, 0);
            b.create(14, TYPE_KEYFRAME_UINT, Some(ObjectRef::Id(12)), None);
            b.set_unsigned(ObjectRef::Id(14), PROP_KEYFRAME_FRAME, 12);
            b.set_unsigned(ObjectRef::Id(14), PROP_KEYFRAME_UINT_VALUE, 1);
            s.apply_command_buffer(&b.finish()).expect("apply");
            let _ = s.step(0.0);
            assert!(s.set_driver_number(ObjectRef::Id(1), PROP_NODE_X, 50.0));
            let mut b_play = NxcbBuilder::new();
            b_play.play(20, ObjectRef::Id(10), &[Some(ObjectRef::Id(3))]);
            s.apply_command_buffer(&b_play.finish()).expect("play");
            let rep = s.step(0.3);
            let order: Vec<&str> = rep
                .ordered_reports
                .iter()
                .map(|r| match r {
                    EngineOrderedReport::Reported(n) => n.as_str(),
                    EngineOrderedReport::ScriptEvent(ev) => ev.name.as_str(),
                })
                .collect();
            assert_eq!(
                order,
                vec!["rm_end", "trig_ev"],
                "transition report from motions.advance must precede synchronous keyframe trigger emission"
            );
        }

        // 5. Rotated Scene3D owner video visibility checks all 4 corners, matching `visible_videos`.
        {
            let mut s = Scene::with_size(200.0, 200.0);
            let mut b = NxcbBuilder::new();
            // 100x100 box at (-20, 50) rotated +45 deg:
            // (0,0)->(-20,50), (100,100)->(-20,191.4) BOTH offscreen left (x=-20 < 0),
            // while corner (100,0)->(+50.7, 120.7) is well INSIDE viewport [0..200, 0..200]!
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.set_number(ObjectRef::Id(1), PROP_NODE_X, -20.0);
            b.set_number(ObjectRef::Id(1), PROP_NODE_Y, 50.0);
            b.set_number(ObjectRef::Id(1), PROP_ROTATION, std::f32::consts::FRAC_PI_4);
            b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 100.0);
            b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 100.0);
            b.create(3, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.create(4, TYPE_SCRIPT_INPUT_VIDEO, Some(ObjectRef::Id(3)), None);
            b.set_text(ObjectRef::Id(4), PROP_COMPONENT_NAME, "vid");
            b.set_asset(
                ObjectRef::Id(4),
                PROP_SCRIPT_INPUT_VIDEO_ASSET_ID,
                "clip.mp4",
            );
            s.apply_command_buffer(&b.finish()).expect("apply");
            let _ = s.step(0.0);

            let vp = Aabb::new(0.0, 0.0, 200.0, 200.0);
            let vis = s.visible_videos(vp);
            assert_eq!(
                vis.len(),
                1,
                "rotated Scene3D video must be in visible_videos"
            );
            let vid = vis[0].video_id;
            assert_eq!(
                s.video_is_visible_in(vid, vp),
                Some(true),
                "video_is_visible_in must use all 4 corners and agree with visible_videos"
            );
        }

        // 6. Replacing a decoded image with a placeholder removes it from Scene3D registry
        //    and marks Scene3D `dirty_render` so stale pixels are never retained.
        {
            let mut file = EngineFile::new_empty(200.0, 200.0).expect("empty");
            let img = StubImg::new(9901, 32, 32);
            let (aid, _) = file.register_image("tex.png", img);
            let mut player = file.instantiate(0).expect("instantiate");
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            player.apply_command_buffer(&b.finish()).expect("apply");
            let _ = player.step(&EngineStepInput::default()).expect("prime");
            assert!(
                player
                    .scene
                    .scene3d
                    .registry
                    .borrow()
                    .images
                    .contains_key("tex.png")
            );
            assert!(
                player
                    .scene
                    .scene3d
                    .registry
                    .borrow()
                    .images_by_id
                    .contains_key(&aid)
            );
            player
                .scene
                .scene3d
                .entry(Scene3dId(0))
                .unwrap()
                .world
                .borrow_mut()
                .dirty_render = false;

            file.register_image_placeholder("tex.png", 32.0, 32.0);
            let _ = player
                .step(&EngineStepInput::default())
                .expect("sync placeholder");
            assert!(
                !player
                    .scene
                    .scene3d
                    .registry
                    .borrow()
                    .images
                    .contains_key("tex.png"),
                "placeholder replacement must clear Scene3D named image"
            );
            assert!(
                !player
                    .scene
                    .scene3d
                    .registry
                    .borrow()
                    .images_by_id
                    .contains_key(&aid),
                "placeholder replacement must clear Scene3D image_by_id"
            );
            assert!(
                player
                    .scene
                    .scene3d
                    .entry(Scene3dId(0))
                    .unwrap()
                    .world
                    .borrow()
                    .dirty_render,
                "placeholder replacement must invalidate Scene3D dirty_render"
            );
        }
    }

    #[test]
    fn round20_regressions() {
        use nux_render_api::{RenderImage, RenderImageSizeState};

        struct ImgStub {
            id: usize,
            size: RenderImageSizeState,
        }
        impl ImgStub {
            fn new(id: usize) -> Rc<dyn RenderImage> {
                Rc::new(Self {
                    id,
                    size: RenderImageSizeState::default(),
                })
            }
        }
        impl RenderImage for ImgStub {
            fn width(&self) -> u32 {
                16
            }
            fn height(&self) -> u32 {
                16
            }
            fn image_identity(&self) -> usize {
                self.id
            }
            fn image_size_state(&self) -> &RenderImageSizeState {
                &self.size
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
            fn retain_image(&self) -> Rc<dyn RenderImage> {
                Self::new(self.id)
            }
        }

        // 1. Recycled VideoId preserves monotonically increasing generations so stale
        //    host decoder callbacks (generation 0) from the retired slot are rejected.
        {
            let mut vt = crate::video::VideoTable::new();
            let v1 = vt.alloc_video(NodeIdx::ROOT);
            assert_eq!(vt.video(v1).unwrap().seek_generation, 0);
            vt.retire_video(v1);
            let v2 = vt.alloc_video(NodeIdx::ROOT);
            assert_eq!(v1, v2);
            assert!(
                vt.video(v2).unwrap().seek_generation >= 1,
                "recycled VideoId must advance seek_generation"
            );
            let accepted = vt
                .present_host_frame(v2, 0, 0.0, || Ok(ImgStub::new(1)))
                .expect("present");
            assert_eq!(
                accepted,
                Some(false),
                "stale generation-0 frame from retired video must be rejected on recycled slot"
            );
        }

        // 5. Conservative morph bounds cover shifted vertices even when deformation budget == 0.
        {
            let mut bin = Vec::new();
            for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
                bin.extend_from_slice(&f.to_le_bytes());
            }
            for f in [0.0f32, 3.0, 0.0, 0.0, 3.0, 0.0, 0.0, 3.0, 0.0] {
                bin.extend_from_slice(&f.to_le_bytes());
            }
            let json_str = format!(
                r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}},{{"buffer":0,"byteOffset":36,"byteLength":36}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}},{{"bufferView":1,"componentType":5126,"count":3,"type":"VEC3","min":[0,3,0],"max":[0,3,0]}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"targets":[{{"POSITION":1}}]}}]}}],"nodes":[{{"mesh":0}}],"scenes":[{{"nodes":[0]}}],"scene":0}}"#,
                bin.len()
            );
            let mut json = json_str.into_bytes();
            while json.len() % 4 != 0 {
                json.push(b' ');
            }
            let total_len = 12 + 8 + json.len() + 8 + bin.len();
            let mut glb = Vec::with_capacity(total_len);
            glb.extend_from_slice(b"glTF");
            glb.extend_from_slice(&2u32.to_le_bytes());
            glb.extend_from_slice(&(total_len as u32).to_le_bytes());
            glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
            glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
            glb.extend_from_slice(&json);
            glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
            glb.extend_from_slice(&0x004E_4942u32.to_le_bytes());
            glb.extend_from_slice(&bin);

            let mut scene = Scene::with_size(200.0, 200.0);
            assert!(scene.register_model3d_asset(1, "morph.glb", &glb).is_ok());
            let reg = Rc::clone(&scene.scene3d.registry);
            let mut w = Scene3dWorld::new(NodeIdx::ROOT, Rc::clone(&reg), Rc::new(Cell::new(1)));
            let h = w
                .spawn_entity(EntityGeometrySource::Model {
                    asset_id: 1,
                    normalize: false,
                })
                .unwrap();
            let slot = h.slot as usize;
            w.anim_state[slot] = Some(EntityAnimState {
                morph_overrides: vec![nux_model3d::MorphWeightOverride::Index(0, 1.0)],
                ..Default::default()
            });
            let mut remaining = 0usize;
            let key = Scene3dWorld::spatial_pose_cache_key(
                1,
                false,
                w.anim_state[slot].as_ref().unwrap(),
                &[],
            );
            let (bmin, bmax, exact) = w
                .evaluated_model_local_bounds(slot, &reg.borrow(), &key, None, &mut remaining)
                .expect("conservative morph bounds");
            assert!(!exact);
            assert!(
                bmin[1] >= 2.99 && bmax[1] >= 3.99,
                "budget-exhausted morph bounds must enclose shifted +3 Y geometry, got {bmin:?}..{bmax:?}"
            );
        }

        // 6. `update_mesh_positions` updates vertex bytes without reallocating index bytes.
        {
            let reg = Rc::new(RefCell::new(Scene3dAssetRegistry::default()));
            let mut w = Scene3dWorld::new(NodeIdx::ROOT, reg, Rc::new(Cell::new(1)));
            let (mesh, bounds) = nux_model3d::primitive::build_plane(1.0, 1.0, 1, 1);
            let mh = w.alloc_procedural_mesh(mesh, bounds, true).unwrap();
            let orig_idx_ptr = w.meshes[mh.slot as usize].index_bytes.as_ptr();
            let orig_idx_len = w.meshes[mh.slot as usize].index_bytes.len();
            assert!(
                w.update_mesh_positions(
                    mh,
                    &[
                        [0.0, 1.0, 0.0],
                        [1.0, 1.0, 0.0],
                        [1.0, 1.0, 1.0],
                        [0.0, 1.0, 1.0],
                    ],
                    false,
                )
                .is_ok()
            );
            assert_eq!(
                w.meshes[mh.slot as usize].index_bytes.as_ptr(),
                orig_idx_ptr
            );
            assert_eq!(w.meshes[mh.slot as usize].index_bytes.len(), orig_idx_len);
        }
    }

    #[test]
    fn round21_regressions() {
        use crate::scene::{PROP_NODE_X, TYPE_LAYOUT_COMPONENT};
        use crate::script::{
            PROP_COMPONENT_NAME, PROP_CUSTOM_TRIGGER_VALUE, TYPE_SCRIPT_INPUT_TRIGGER,
        };
        use nux_kernels::css_layout::keys as css_keys;

        // 1. Sleeping Scene3D with a resize callback does NOT keep `has_pending_pixel_ratio_resize`
        //    true while asleep, and still delivers the resize when it wakes.
        {
            let mut s = Scene::with_size(200.0, 200.0);
            s.register_script_bytecode(
                1,
                "pr_sleep.luau",
                compile_luau(
                    r#"return function(scene)
                        return {
                            resize = function(self, w, h)
                                scene:emit("resized", scene.pixelRatio)
                            end,
                        }
                    end"#,
                ),
            );
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            s.apply_command_buffer(&b.finish()).expect("apply");
            let _ = s.step(0.0);

            // Put parent asleep, then change pixel ratio.
            let mut b_sleep = NxcbBuilder::new();
            b_sleep.sleep(true, &[ObjectRef::Id(1)]);
            s.apply_command_buffer(&b_sleep.finish()).expect("sleep");
            assert!(s.set_pixel_ratio(2.0));
            assert!(
                !s.scene3d.has_pending_pixel_ratio_resize(&s.tree),
                "sleeping Scene3D must not keep has_pending_pixel_ratio_resize true"
            );

            // Wake parent: pending pixel_ratio_dirty now demands resize and delivers 2.0!
            let mut b_wake = NxcbBuilder::new();
            b_wake.sleep(false, &[ObjectRef::Id(1)]);
            s.apply_command_buffer(&b_wake.finish()).expect("wake");
            assert!(s.scene3d.has_pending_pixel_ratio_resize(&s.tree));
            let rep = s.step(0.0);
            assert!(
                rep.script_events
                    .iter()
                    .any(|e| e.name == "resized" && e.payload == ScriptEventPayload::Number(2.0)),
                "deferred pixel-ratio resize must fire on wake: {:?}",
                rep.script_events
            );
            assert!(!s.scene3d.has_pending_pixel_ratio_resize(&s.tree));
        }

        // 2. Skinned primitive without morph targets caches unskinned `prim_morph_bounds`
        //    so budget-exhausted fallback bounds don't double-apply rest-pose skinning.
        {
            // Triangle in bind space [0..1, 0..1, 0], joint 0 translates by +10 X,
            // inverseBindMatrix = identity -> baked rest vertex is at X=[10..11],
            // while unskinned source positions are at X=[0..1].
            let mut bin = Vec::new();
            // Accessor 0: POSITION (3 x vec3) = (0,0,0), (1,0,0), (0,1,0)
            for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
                bin.extend_from_slice(&f.to_le_bytes());
            }
            // Accessor 1: JOINTS_0 (3 x u8x4) = [0,0,0,0] * 3 (12 bytes)
            bin.extend_from_slice(&[0u8; 12]);
            // Accessor 2: WEIGHTS_0 (3 x vec4) = [1,0,0,0] * 3 (48 bytes)
            for _ in 0..3 {
                for f in [1.0f32, 0.0, 0.0, 0.0] {
                    bin.extend_from_slice(&f.to_le_bytes());
                }
            }
            // Accessor 3: IBM (1 x mat4 identity = 64 bytes)
            for f in [
                1.0f32, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
            ] {
                bin.extend_from_slice(&f.to_le_bytes());
            }
            let json_str = format!(
                r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}},{{"buffer":0,"byteOffset":36,"byteLength":12}},{{"buffer":0,"byteOffset":48,"byteLength":48}},{{"buffer":0,"byteOffset":96,"byteLength":64}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}},{{"bufferView":1,"componentType":5121,"count":3,"type":"VEC4"}},{{"bufferView":2,"componentType":5126,"count":3,"type":"VEC4"}},{{"bufferView":3,"componentType":5126,"count":1,"type":"MAT4"}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0,"JOINTS_0":1,"WEIGHTS_0":2}}}}]}}],"skins":[{{"joints":[1],"inverseBindMatrices":3}}],"nodes":[{{"mesh":0,"skin":0}},{{"name":"Root","translation":[10,0,0]}}],"scenes":[{{"nodes":[0,1]}}],"scene":0}}"#,
                bin.len()
            );
            let mut json = json_str.into_bytes();
            while json.len() % 4 != 0 {
                json.push(b' ');
            }
            let total_len = 12 + 8 + json.len() + 8 + bin.len();
            let mut glb = Vec::with_capacity(total_len);
            glb.extend_from_slice(b"glTF");
            glb.extend_from_slice(&2u32.to_le_bytes());
            glb.extend_from_slice(&(total_len as u32).to_le_bytes());
            glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
            glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
            glb.extend_from_slice(&json);
            glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
            glb.extend_from_slice(&0x004E_4942u32.to_le_bytes());
            glb.extend_from_slice(&bin);

            let mut scene = Scene::with_size(200.0, 200.0);
            assert!(scene.register_model3d_asset(1, "skin.glb", &glb).is_ok());
            let reg = Rc::clone(&scene.scene3d.registry);
            let mut w = Scene3dWorld::new(NodeIdx::ROOT, Rc::clone(&reg), Rc::new(Cell::new(1)));
            let h = w
                .spawn_entity(EntityGeometrySource::Model {
                    asset_id: 1,
                    normalize: false,
                })
                .unwrap();
            let slot = h.slot as usize;
            // Rotate joint 1 (at translation [10, 0, 0]) by +90 deg around Y:
            // unskinned bind verts [0..1, 0..1, 0] rotate to [10, 0..1, -1..0],
            // whereas double-skinned baked verts [10..11, 0..1, 0] would land at Z=[-11..-10]!
            w.anim_state[slot] = Some(EntityAnimState {
                bone_overrides: vec![nux_model3d::BoneRotationOverride::replace(
                    1usize,
                    nux_model3d::quat::from_axis_angle(
                        [0.0, 1.0, 0.0],
                        std::f32::consts::FRAC_PI_2,
                    ),
                )],
                ..Default::default()
            });
            let mut remaining = 0usize;
            let key = Scene3dWorld::spatial_pose_cache_key(
                1,
                false,
                w.anim_state[slot].as_ref().unwrap(),
                &[],
            );
            let (bmin, bmax, exact) = w
                .evaluated_model_local_bounds(slot, &reg.borrow(), &key, None, &mut remaining)
                .expect("fallback skinned bounds");
            assert!(!exact);
            assert!(
                bmin[2] > -2.0 && bmax[2] >= -0.01 && bmin[0] <= 10.01 && bmax[0] >= 9.99,
                "fallback bounds must use unskinned source bounds, not double-skinned baked verts: {bmin:?}..{bmax:?}"
            );
        }

        // 3. Eager Scene3D initialization updates world transforms so a translated Scene3D
        //    receives its very first pointer event at its shifted world bounds before step().
        {
            let mut s = Scene::with_size(400.0, 400.0);
            s.register_script_bytecode(
                1,
                "shifted_ptr.luau",
                compile_luau(
                    r#"return function(scene)
                        return {
                            pointerDown = function(self, ev)
                                scene:emit("hit_x", ev.x)
                                ev:consume()
                            end,
                        }
                    end"#,
                ),
            );
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.set_number(ObjectRef::Id(1), PROP_NODE_X, 150.0);
            b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 100.0);
            b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 100.0);
            b.create(3, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            s.apply_command_buffer(&b.finish()).expect("apply");
            // Immediately dispatch pointerDown at x=200 (inside [150..250]) BEFORE calling step()!
            let out = s.pointer_down_with_id(200.0, 50.0, 1);
            assert!(
                out.script_captured.is_some(),
                "first pointer event on translated Scene3D must hit shifted bounds"
            );
            let rep = s.step(0.0);
            assert!(
                rep.script_events
                    .iter()
                    .any(|e| e.name == "hit_x" && e.payload == ScriptEventPayload::Number(50.0)),
                "pointer local x must be 200 - 150 = 50, got {:?}",
                rep.script_events
            );
        }

        // 4. Subsequent trigger written to a Scene3D created asleep (before first initialization)
        //    is preserved across first instantiation and fires on wake.
        {
            let mut s = Scene::with_size(200.0, 200.0);
            s.register_script_bytecode(
                1,
                "sleep_trig.luau",
                compile_luau(
                    r#"return function(scene)
                        return {
                            kick = function(self)
                                scene:emit("kicked")
                            end,
                        }
                    end"#,
                ),
            );
            let mut b1 = NxcbBuilder::new();
            b1.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b1.sleep(true, &[ObjectRef::Id(1)]);
            b1.create(2, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b1.set_unsigned(ObjectRef::Id(2), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            b1.create(3, TYPE_SCRIPT_INPUT_TRIGGER, Some(ObjectRef::Id(2)), None);
            b1.set_text(ObjectRef::Id(3), PROP_COMPONENT_NAME, "kick");
            s.apply_command_buffer(&b1.finish()).expect("create asleep");
            let rep0 = s.step(0.0);
            assert!(rep0.script_events.is_empty());

            // Fire trigger while STILL asleep and STILL uninitialized!
            let mut b2 = NxcbBuilder::new();
            b2.set_unsigned(ObjectRef::Id(3), PROP_CUSTOM_TRIGGER_VALUE, 1);
            s.apply_command_buffer(&b2.finish()).expect("fire asleep");
            let rep1 = s.step(0.0);
            assert!(rep1.script_events.is_empty(), "must not fire while asleep");

            // Now wake up -> instantiates AND delivers deferred trigger!
            let mut b3 = NxcbBuilder::new();
            b3.sleep(false, &[ObjectRef::Id(1)]);
            s.apply_command_buffer(&b3.finish()).expect("wake");
            let rep2 = s.step(0.0);
            assert!(
                rep2.script_events.iter().any(|e| e.name == "kicked"),
                "trigger fired before first init while asleep must be delivered on wake: {:?}",
                rep2.script_events
            );
        }

        // 5. Non-Material3D shaders are not retained in Scene3dAssetRegistry, while Material3D
        //    shaders share `Arc<[u8]>` artifact storage without copying bytes.
        {
            let mut s = Scene::with_size(200.0, 200.0);
            let surf_bytes: std::sync::Arc<[u8]> = std::sync::Arc::from([1u8, 2, 3, 4]);
            let mat_bytes: std::sync::Arc<[u8]> = std::sync::Arc::from([5u8, 6, 7, 8]);
            let make_iface = |hook_kind| nux_render_api::ShaderInterface {
                hook_kind,
                geometry: nux_render_api::ShaderGeometryKind::Quad,
                material_flags: Material3dFlags::default(),
                reads: nux_render_api::ShaderReadFlags::default(),
                ubo_size: 0,
                fields: Vec::new(),
                textures: Vec::new(),
                passes: Vec::new(),
            };
            s.scene3d
                .sync_shader_asset(crate::shader::RegisteredShaderAsset {
                    asset_id: 10,
                    name: "surf.wgsl".to_owned(),
                    artifact_bytes: std::sync::Arc::clone(&surf_bytes),
                    provenance: None,
                    interface: make_iface(ShaderHookKind::Surface),
                });
            s.scene3d
                .sync_shader_asset(crate::shader::RegisteredShaderAsset {
                    asset_id: 11,
                    name: "mat.wgsl".to_owned(),
                    artifact_bytes: std::sync::Arc::clone(&mat_bytes),
                    provenance: None,
                    interface: make_iface(ShaderHookKind::Material3d),
                });
            let reg = s.scene3d.registry.borrow();
            assert!(!reg.shaders_by_id.contains_key(&10));
            assert!(std::sync::Arc::ptr_eq(
                &reg.shaders_by_id.get(&11).unwrap().artifact_bytes,
                &mat_bytes
            ));
        }
    }

    #[test]
    fn round22_regressions() {
        use crate::scene::Scene;

        // 1. Inert decorative `<canvas>` and declining `<canvas>` overlays pass taps
        //    through to pressable siblings underneath.
        {
            let mut s = Scene::with_size(200.0, 200.0);
            let decorative_bc = compile_luau(
                r#"
                return function()
                    return {
                        draw = function(self, renderer) end,
                    }
                end
                "#,
            );
            let declining_bc = compile_luau(
                r#"
                return function()
                    return {
                        pointerDown = function(self, ev)
                            -- Declines press (does not call ev:consume()).
                        end,
                    }
                end
                "#,
            );
            s.register_script_bytecode(1, "decor.luau", decorative_bc);
            s.register_script_bytecode(2, "decline.luau", declining_bc);

            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0);
            b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0);
            // Pressable button sibling underneath at (0,0)-(200,200).
            b.create(3, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None);
            b.create(4, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(3)), None);
            b.set_unsigned(ObjectRef::Id(4), css_keys::WIDTH_KIND, 1);
            b.set_number(ObjectRef::Id(4), css_keys::WIDTH_KIND + 1, 200.0);
            b.set_unsigned(ObjectRef::Id(4), css_keys::HEIGHT_KIND, 1);
            b.set_number(ObjectRef::Id(4), css_keys::HEIGHT_KIND + 1, 200.0);
            b.set_unsigned(ObjectRef::Id(4), css_keys::PRESSABLE, 1);
            // Inert decorative `<canvas>` painted above the button (`after = Some(Id(3))`).
            b.create(
                5,
                crate::script::TYPE_SCRIPTED_DRAWABLE,
                Some(ObjectRef::Id(1)),
                Some(ObjectRef::Id(3)),
            );
            b.set_unsigned(
                ObjectRef::Id(5),
                crate::script::PROP_SCRIPTED_DRAWABLE_ASSET_ID,
                1,
            );
            // Interactive-declining `<canvas>` painted above both (`after = Some(Id(5))`).
            b.create(
                6,
                crate::script::TYPE_SCRIPTED_DRAWABLE,
                Some(ObjectRef::Id(1)),
                Some(ObjectRef::Id(5)),
            );
            b.set_unsigned(
                ObjectRef::Id(6),
                crate::script::PROP_SCRIPTED_DRAWABLE_ASSET_ID,
                2,
            );
            s.apply_command_buffer(&b.finish()).unwrap();
            let _ = s.step(0.0);

            let btn_node = s.resolve_ref(ObjectRef::Id(3)).unwrap();
            let down = s.pointer_down(100.0, 100.0);
            assert_eq!(
                down.pressed_node,
                Some(btn_node),
                "inert and declining canvas overlays must pass press down to pressable sibling"
            );
            let up = s.pointer_up(100.0, 100.0);
            assert_eq!(
                up.clicked_node,
                Some(btn_node),
                "inert and declining canvas overlays must pass press up to fire Tap on pressable sibling"
            );
        }

        // 2. Audio stop commands survive same-batch Scene3D retirement, and retiring
        //    a Scene3D with already-published playback synthesizes a stop command.
        {
            let mut s = Scene::with_size(200.0, 200.0);
            let bc = compile_luau(
                r#"
                return function(scene)
                    local bgm = scene:audio("sfx/loop.mp3")
                    local amb = scene:audio("sfx/amb.mp3")
                    return {
                        init = function(self)
                            bgm:play({ loop = true })
                            amb:play({ loop = true })
                        end,
                        stopBgm = function(self)
                            bgm:stop()
                        end,
                    }
                end
                "#,
            );
            s.register_script_bytecode(1, "audio_teardown.luau", bc);
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            b.create(
                3,
                crate::script::TYPE_SCRIPT_INPUT_TRIGGER,
                Some(ObjectRef::Id(2)),
                None,
            );
            b.set_text(
                ObjectRef::Id(3),
                crate::script::PROP_COMPONENT_NAME,
                "stopBgm",
            );
            s.apply_command_buffer(&b.finish()).unwrap();
            let first = s.step(0.0);
            assert_eq!(first.audio_commands.len(), 2);
            assert!(first.audio_commands.iter().all(|c| !c.stop));

            // Fire explicit stopBgm AND drop the owning box in the same command batch.
            let mut b2 = NxcbBuilder::new();
            b2.set_unsigned(
                ObjectRef::Id(3),
                crate::script::PROP_CUSTOM_TRIGGER_VALUE,
                1,
            );
            b2.drop_element(ObjectRef::Id(1));
            s.apply_command_buffer(&b2.finish()).unwrap();
            let second = s.step(0.0);
            let mut stopped: Vec<String> = second
                .audio_commands
                .iter()
                .filter(|c| c.stop)
                .map(|c| c.path.clone())
                .collect();
            stopped.sort();
            assert_eq!(
                stopped,
                vec!["sfx/amb.mp3".to_owned(), "sfx/loop.mp3".to_owned()],
                "both explicitly stopped and still-playing clips must publish stop commands on teardown"
            );
        }

        // 3. `Scene::register_image` preserves existing name aliases in both ScriptTable and Scene3dTable.
        {
            use nux_render_api::RenderImageSizeState;
            struct ImgStub {
                id: usize,
                size: RenderImageSizeState,
            }
            impl ImgStub {
                fn new(id: usize) -> Rc<dyn RenderImage> {
                    Rc::new(Self {
                        id,
                        size: RenderImageSizeState::default(),
                    })
                }
            }
            impl RenderImage for ImgStub {
                fn width(&self) -> u32 {
                    16
                }
                fn height(&self) -> u32 {
                    16
                }
                fn image_identity(&self) -> usize {
                    self.id
                }
                fn image_size_state(&self) -> &RenderImageSizeState {
                    &self.size
                }
                fn as_any(&self) -> &dyn std::any::Any {
                    self
                }
                fn retain_image(&self) -> Rc<dyn RenderImage> {
                    Self::new(self.id)
                }
            }
            let mut s = Scene::with_size(100.0, 100.0);
            let img1: Rc<dyn RenderImage> = ImgStub::new(101);
            let img2: Rc<dyn RenderImage> = ImgStub::new(202);
            let id2 = img2.image_identity();
            s.register_named_image(7, "hero", img1);
            s.register_image(7, img2);

            let reg = s.scene3d.registry.borrow();
            assert_eq!(
                reg.images.get("hero").map(|i| i.image_identity()),
                Some(id2),
                "Scene3dTable must retain alias 'hero' with updated pixels"
            );
            assert_eq!(
                reg.images_by_id.get(&7).map(|i| i.image_identity()),
                Some(id2)
            );
            drop(reg);
            assert_eq!(
                s.scripts.image_identity_by_name("hero"),
                Some(id2),
                "ScriptTable must retain alias 'hero' with updated pixels"
            );
        }

        // 4. Frozen / failing controller tables propagate input write errors on init and live writes.
        {
            let mut s = Scene::with_size(100.0, 100.0);
            let init_frozen_bc = compile_luau(
                r#"
                return function(scene)
                    return table.freeze({
                        init = function(self)
                            scene:emit("shouldNotRun", 1)
                        end,
                    })
                end
                "#,
            );
            let live_err_bc = compile_luau(
                r#"
                return function(scene)
                    local t = {
                        init = function(self)
                            table.freeze(self)
                        end,
                        update = function(self)
                            if (self.speed or 0) > 1 then
                                scene:emit("staleUpdate", self.speed)
                            end
                        end,
                    }
                    return t
                end
                "#,
            );
            s.register_script_bytecode(1, "init_frozen.luau", init_frozen_bc);
            s.register_script_bytecode(2, "live_frozen.luau", live_err_bc);

            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            b.create(
                3,
                crate::script::TYPE_SCRIPT_INPUT_NUMBER,
                Some(ObjectRef::Id(2)),
                None,
            );
            b.set_text(
                ObjectRef::Id(3),
                crate::script::PROP_COMPONENT_NAME,
                "speed",
            );
            b.set_number(
                ObjectRef::Id(3),
                crate::script::PROP_CUSTOM_NUMBER_VALUE,
                2.0,
            );
            b.create(4, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(4), PROP_SCENE3D_SCRIPT_ASSET_ID, 2);
            b.create(
                5,
                crate::script::TYPE_SCRIPT_INPUT_NUMBER,
                Some(ObjectRef::Id(4)),
                None,
            );
            b.set_text(
                ObjectRef::Id(5),
                crate::script::PROP_COMPONENT_NAME,
                "speed",
            );
            b.set_number(
                ObjectRef::Id(5),
                crate::script::PROP_CUSTOM_NUMBER_VALUE,
                1.0,
            );
            s.apply_command_buffer(&b.finish()).unwrap();
            let first = s.step(0.0);
            assert!(
                first.script_events.is_empty(),
                "init on frozen controller table with inputs must fail before running init()"
            );
            let e0 = s.scene3d.entry(Scene3dId(0)).unwrap();
            assert!(!e0.initialized && e0.init_failed && e0.last_error.is_some());
            let e1 = s.scene3d.entry(Scene3dId(1)).unwrap();
            assert!(e1.initialized && !e1.init_failed && e1.last_error.is_none());

            // Live write into now-frozen controller table must fail and never run stale update().
            let mut b2 = NxcbBuilder::new();
            b2.set_number(
                ObjectRef::Id(5),
                crate::script::PROP_CUSTOM_NUMBER_VALUE,
                5.0,
            );
            s.apply_command_buffer(&b2.finish()).unwrap();
            let second = s.step(0.0);
            assert!(second.script_events.is_empty());
            let e1_after = s.scene3d.entry(Scene3dId(1)).unwrap();
            assert!(e1_after.init_failed && e1_after.last_error.is_some());
        }

        // 5. Multi-pointer `pointer_cancel()` dispatches callbacks in ascending pointer_id order.
        {
            let mut s = Scene::with_size(200.0, 200.0);
            let bc = compile_luau(
                r#"
                return function(scene)
                    return {
                        pointerDown = function(self, ev)
                            ev:consume()
                        end,
                        pointerCancel = function(self, ev)
                            scene:emit("cancel", ev.id)
                        end,
                    }
                end
                "#,
            );
            s.register_script_bytecode(1, "multi_cancel.luau", bc);
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0);
            b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0);
            b.create(3, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            s.apply_command_buffer(&b.finish()).unwrap();
            let _ = s.step(0.0);

            for pid in [30, 5, 19, 1, 12] {
                let down = s.pointer_down_with_id(100.0, 100.0, pid);
                assert!(down.script_captured.is_some());
            }
            let _ = s.pointer_cancel();
            let out = s.step(0.0);
            let cancelled: Vec<i32> = out
                .script_events
                .iter()
                .filter(|ev| ev.name == "cancel")
                .filter_map(|ev| match ev.payload {
                    ScriptEventPayload::Number(n) => Some(n as i32),
                    _ => None,
                })
                .collect();
            assert_eq!(cancelled, vec![1, 5, 12, 19, 30]);
        }

        // 6. Skinned mesh raycast shares deformation work between broad-phase and narrow-phase
        //    so cold vs warm bounds cache produce identical narrow-phase results.
        {
            // Build a skinned GLB with 12,000 vertices (4,000 triangles) around the outer rim
            // at x in [0.6, 1.0] and [-1.0, -0.6] leaving an open center at (0, 0, 0).
            // 3 distinct poses = 36,000 verts <= 65,536, whereas double-charging = 72,000 > 65,536.
            let tri_count = 4_000usize;
            let vert_count = tri_count * 3;
            let pos_bytes = vert_count * 12;
            let joints_bytes = vert_count * 4;
            let weights_bytes = vert_count * 16;
            let ibm_bytes = 64usize;
            let mut bin = Vec::with_capacity(pos_bytes + joints_bytes + weights_bytes + ibm_bytes);
            for ti in 0..tri_count {
                let sign = if ti % 2 == 0 { 1.0f32 } else { -1.0f32 };
                for p in [
                    [sign * 0.6, -0.5, 0.0],
                    [sign * 1.0, -0.5, 0.0],
                    [sign * 0.8, 0.5, 0.0],
                ] {
                    for f in p {
                        bin.extend_from_slice(&f.to_le_bytes());
                    }
                }
            }
            bin.resize(pos_bytes + joints_bytes, 0u8);
            for _ in 0..vert_count {
                for f in [1.0f32, 0.0, 0.0, 0.0] {
                    bin.extend_from_slice(&f.to_le_bytes());
                }
            }
            for f in [
                1.0f32, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
            ] {
                bin.extend_from_slice(&f.to_le_bytes());
            }
            let json_str = format!(
                r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":{}}},{{"buffer":0,"byteOffset":{},"byteLength":{}}},{{"buffer":0,"byteOffset":{},"byteLength":{}}},{{"buffer":0,"byteOffset":{},"byteLength":64}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":{},"type":"VEC3","min":[-1,-0.5,0],"max":[1,0.5,0]}},{{"bufferView":1,"componentType":5121,"count":{},"type":"VEC4"}},{{"bufferView":2,"componentType":5126,"count":{},"type":"VEC4"}},{{"bufferView":3,"componentType":5126,"count":1,"type":"MAT4"}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0,"JOINTS_0":1,"WEIGHTS_0":2}}}}]}}],"skins":[{{"joints":[1],"inverseBindMatrices":3}}],"nodes":[{{"mesh":0,"skin":0}},{{"name":"joint0"}}],"scenes":[{{"nodes":[0,1]}}],"scene":0}}"#,
                bin.len(),
                pos_bytes,
                pos_bytes,
                joints_bytes,
                pos_bytes + joints_bytes,
                weights_bytes,
                pos_bytes + joints_bytes + weights_bytes,
                vert_count,
                vert_count,
                vert_count,
            );
            let mut json = json_str.into_bytes();
            while json.len() % 4 != 0 {
                json.push(b' ');
            }
            let total_len = 12 + 8 + json.len() + 8 + bin.len();
            let mut glb = Vec::with_capacity(total_len);
            glb.extend_from_slice(b"glTF");
            glb.extend_from_slice(&2u32.to_le_bytes());
            glb.extend_from_slice(&(total_len as u32).to_le_bytes());
            glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
            glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
            glb.extend_from_slice(&json);
            glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
            glb.extend_from_slice(&0x004E_4942u32.to_le_bytes());
            glb.extend_from_slice(&bin);

            let mut scene = Scene::with_size(200.0, 200.0);
            assert!(scene.register_model3d_asset(99, "rim.glb", &glb).is_ok());
            let reg = Rc::clone(&scene.scene3d.registry);
            let mut world =
                Scene3dWorld::new(NodeIdx::NONE, Rc::clone(&reg), Rc::new(Cell::new(1)));
            for (idx, angle) in [0.05f32, 0.10, 0.15].into_iter().enumerate() {
                let ent = world
                    .spawn_entity(EntityGeometrySource::Model {
                        asset_id: 99,
                        normalize: false,
                    })
                    .expect("spawn");
                let slot = ent.slot as usize;
                world.local_pos[slot] = [0.0, 0.0, -(idx as f32) * 2.0];
                world.collider[slot] = ColliderKind::Mesh;
                world.anim_state[slot] = Some(EntityAnimState {
                    bone_overrides: vec![nux_model3d::BoneRotationOverride::replace(
                        1usize,
                        nux_model3d::quat::from_axis_angle([0.0, 0.0, 1.0], angle),
                    )],
                    ..Default::default()
                });
                world.dirty_world[slot] = true;
                world.anim_bounds_dirty[slot] = true;
            }
            world.dirty_transforms = true;
            // Ray shoots straight down the center hole (0, 0, 5) -> (0, 0, -1):
            // AABB hits all 3, triangles miss all 3. Both cold and warm queries MUST miss!
            let hits_cold = world.raycast_all([0.0, 0.0, 5.0], [0.0, 0.0, -1.0], 50.0, u32::MAX);
            let hits_warm = world.raycast_all([0.0, 0.0, 5.0], [0.0, 0.0, -1.0], 50.0, u32::MAX);
            assert!(
                hits_cold.is_empty(),
                "cold raycast must not double-spend deform budget and fall back to AABB hit: {hits_cold:?}"
            );
            assert_eq!(hits_cold.len(), hits_warm.len());
        }
    }

    #[test]
    fn round23_regressions() {
        use crate::nxcb::NxcbBuilder;
        use crate::scene::Scene;

        // 2. `register_image_placeholder(id, name)` retains the alias until `register_image(id, img)`
        //    arrives, restoring name-bound `<canvas>` and `<scene3d>` inputs.
        {
            use nux_render_api::RenderImageSizeState;
            struct DummyImg {
                id: usize,
                size: RenderImageSizeState,
            }
            impl DummyImg {
                fn new(id: usize) -> Rc<dyn RenderImage> {
                    Rc::new(Self {
                        id,
                        size: RenderImageSizeState::default(),
                    })
                }
            }
            impl RenderImage for DummyImg {
                fn width(&self) -> u32 {
                    8
                }
                fn height(&self) -> u32 {
                    8
                }
                fn image_identity(&self) -> usize {
                    self.id
                }
                fn image_size_state(&self) -> &RenderImageSizeState {
                    &self.size
                }
                fn as_any(&self) -> &dyn std::any::Any {
                    self
                }
                fn retain_image(&self) -> Rc<dyn RenderImage> {
                    Self::new(self.id)
                }
            }
            let mut s = Scene::with_size(100.0, 100.0);
            s.register_image_placeholder(7, "hero");
            assert!(s.scripts.image_identity_by_name("hero").is_none());
            assert!(!s.scene3d.registry.borrow().images.contains_key("hero"));
            let img: Rc<dyn RenderImage> = DummyImg::new(777);
            s.register_image(7, img);
            assert_eq!(
                s.scripts.image_identity_by_name("hero"),
                Some(777),
                "placeholder alias must survive until decoded pixels arrive by ID in ScriptTable"
            );
            assert_eq!(
                s.scene3d
                    .registry
                    .borrow()
                    .images
                    .get("hero")
                    .map(|i| i.image_identity()),
                Some(777),
                "placeholder alias must survive until decoded pixels arrive by ID in Scene3dTable"
            );
        }

        // 3. Replacing `scriptAssetId` and hot-reloading bytecode stop prior audio with the old
        //    owner_id, drop unpublished plays, and allocate a fresh owner_id for the new controller.
        {
            let mut s = Scene::with_size(200.0, 200.0);
            let bc_a = compile_luau(
                r#"
                return function(scene)
                    local bgm = scene:audio("sfx/a.mp3")
                    return {
                        init = function(self)
                            bgm:play({ loop = true })
                        end,
                    }
                end
                "#,
            );
            let bc_b = compile_luau(
                r#"
                return function(scene)
                    local bgm = scene:audio("sfx/a.mp3")
                    return {
                        init = function(self)
                            bgm:play({ loop = true })
                        end,
                    }
                end
                "#,
            );
            s.register_script_bytecode(1, "a.luau", bc_a);
            s.register_script_bytecode(2, "b.luau", bc_b.clone());
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            s.apply_command_buffer(&b.finish()).unwrap();
            let first = s.step(0.0);
            assert_eq!(first.audio_commands.len(), 1);
            assert!(!first.audio_commands[0].stop);
            let owner1 = first.audio_commands[0].owner_id;
            assert!(owner1 >= 1);

            // Replace scriptAssetId 1 -> 2.
            let mut b2 = NxcbBuilder::new();
            b2.set_unsigned(ObjectRef::Id(2), PROP_SCENE3D_SCRIPT_ASSET_ID, 2);
            s.apply_command_buffer(&b2.finish()).unwrap();
            let second = s.step(0.0);
            assert!(
                second
                    .audio_commands
                    .iter()
                    .any(|c| c.stop && c.owner_id == owner1 && c.path == "sfx/a.mp3"),
                "replacing scriptAssetId must stop prior controller audio with old owner_id: {:?}",
                second.audio_commands
            );
            let play2 = second
                .audio_commands
                .iter()
                .find(|c| !c.stop && c.path == "sfx/a.mp3")
                .expect("new controller play");
            let owner2 = play2.owner_id;
            assert_ne!(
                owner1, owner2,
                "new controller must receive a fresh owner_id"
            );

            // Hot-reload bytecode for script 2.
            let bc_b2 = compile_luau(
                r#"
                return function(scene)
                    return {}
                end
                "#,
            );
            s.register_script_bytecode(2, "b.luau", bc_b2);
            let third = s.step(0.0);
            assert_eq!(third.audio_commands.len(), 1);
            assert!(third.audio_commands[0].stop);
            assert_eq!(third.audio_commands[0].owner_id, owner2);
            assert_eq!(third.audio_commands[0].path, "sfx/a.mp3");
        }

        // 4. Published audio tracking evicts oldest clip with an explicit stop so every active
        //    published clip remains stoppable on teardown even after >256 distinct paths.
        {
            let mut table = Scene3dTable::new();
            let sid = table.alloc_scene3d(NodeIdx(1), None);
            let owner = table.entry(sid).unwrap().audio_owner_id;
            for i in 0..=MAX_PENDING_SCENE3D_AUDIO {
                table.pending_audio.push(Scene3dAudioCommand {
                    node: NodeIdx(1),
                    owner_id: owner,
                    path: format!("sfx/c_{i}.wav"),
                    stop: false,
                    volume: 1.0,
                    pitch: 1.0,
                    looping: false,
                });
                let published = table.take_pending_audio();
                if i < MAX_PENDING_SCENE3D_AUDIO {
                    assert_eq!(published.len(), 1);
                    assert!(!published[0].stop);
                } else {
                    assert_eq!(
                        published.len(),
                        2,
                        "overflow publish must emit eviction stop first"
                    );
                    assert!(published[0].stop && published[0].path == "sfx/c_0.wav");
                    assert_eq!(published[0].owner_id, owner);
                    assert!(!published[1].stop && published[1].path == format!("sfx/c_{i}.wav"));
                }
            }
            table.retire_scene3d(sid);
            let teardown = table.take_pending_audio();
            assert_eq!(teardown.len(), MAX_PENDING_SCENE3D_AUDIO);
            assert!(teardown.iter().all(|c| c.stop && c.owner_id == owner));
            assert!(
                teardown
                    .iter()
                    .any(|c| c.path == format!("sfx/c_{MAX_PENDING_SCENE3D_AUDIO}.wav")),
                "newest clip must be stopped on teardown"
            );
            assert!(
                !teardown.iter().any(|c| c.path == "sfx/c_0.wav"),
                "already-evicted clip must not be stopped twice"
            );
        }
    }

    #[test]
    fn round24_regressions() {
        use crate::nxcb::NxcbBuilder;
        use crate::player::{EngineFile, EnginePointerEvent, EngineStepInput};
        use crate::scene::{ApplyError, BatchProblem, Scene};
        use nux_kernels::css_layout::keys as css_keys;
        use nux_render_api::RenderImageSizeState;

        // 2. Resizing a `<scene3d>` box via NXCB updates bounds and `scene.width`/`height`
        //    before pointer dispatch in the immediately following `EnginePlayer::step`.
        {
            let mut file = EngineFile::new_empty(300.0, 300.0).unwrap();
            let bc = compile_luau(
                r#"
                return function(scene)
                    return {
                        pointerDown = function(self, ev)
                            scene:emit("w", scene.width)
                            ev:consume()
                        end,
                    }
                end
                "#,
            );
            let (script_id, _) = file.register_script("resize_hit.luau", bc);
            let mut player = file.instantiate(0).unwrap();
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 100.0);
            b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 100.0);
            b.create(3, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, script_id);
            player.scene.apply_command_buffer(&b.finish()).unwrap();
            let _ = player.step(&EngineStepInput::default()).unwrap();

            // Enlarge width from 100 -> 240 via NXCB, then immediately tap at x=200 in next step.
            let mut b2 = NxcbBuilder::new();
            b2.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 240.0);
            player.scene.apply_command_buffer(&b2.finish()).unwrap();
            let step = player
                .step(&EngineStepInput {
                    dt: 0.0,
                    pointer_events: vec![EnginePointerEvent::Down {
                        x: 200.0,
                        y: 50.0,
                        pointer_id: 1,
                    }],
                    ..EngineStepInput::default()
                })
                .unwrap();
            assert!(
                step.taken_pointer,
                "pointer inside newly enlarged Scene3D area must hit before advance"
            );
            assert!(
                step.script_events.iter().any(
                    |ev| ev.name == "w" && matches!(ev.payload, ScriptEventPayload::Number(w) if (w - 240.0).abs() < 1e-3)
                ),
                "pointerDown must observe updated scene.width=240: {:?}",
                step.script_events
            );
        }

        // 3. Failing `advance()` stops previously published looping audio and discards
        //    play commands queued by the failing callback.
        {
            let mut s = Scene::with_size(200.0, 200.0);
            let bc = compile_luau(
                r#"
                return function(scene)
                    local bgm = scene:audio("sfx/bgm.mp3")
                    local bad = scene:audio("sfx/should_not_play.wav")
                    local tick = 0
                    return {
                        init = function(self)
                            bgm:play({ loop = true })
                        end,
                        advance = function(self, dt)
                            tick += 1
                            if tick == 2 then
                                bad:play()
                                error("advance boom")
                            end
                            return true
                        end,
                    }
                end
                "#,
            );
            s.register_script_bytecode(1, "fail_audio.luau", bc);
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            s.apply_command_buffer(&b.finish()).unwrap();
            let s1 = s.step(1.0 / 60.0);
            assert_eq!(s1.audio_commands.len(), 1);
            assert!(!s1.audio_commands[0].stop && s1.audio_commands[0].path == "sfx/bgm.mp3");
            let owner = s1.audio_commands[0].owner_id;

            let s2 = s.step(1.0 / 60.0);
            assert_eq!(
                s2.audio_commands.len(),
                1,
                "failing advance must discard new play and emit only stop for published loop: {:?}",
                s2.audio_commands
            );
            assert!(s2.audio_commands[0].stop);
            assert_eq!(s2.audio_commands[0].owner_id, owner);
            assert_eq!(s2.audio_commands[0].path, "sfx/bgm.mp3");
        }

        // 4. Unregistering an old image ID with a reassigned name alias must preserve
        //    the current owner's named image in both ScriptTable and Scene3dTable.
        {
            struct ImgStub {
                id: usize,
                size: RenderImageSizeState,
            }
            impl ImgStub {
                fn new(id: usize) -> Rc<dyn RenderImage> {
                    Rc::new(Self {
                        id,
                        size: RenderImageSizeState::default(),
                    })
                }
            }
            impl RenderImage for ImgStub {
                fn width(&self) -> u32 {
                    8
                }
                fn height(&self) -> u32 {
                    8
                }
                fn image_identity(&self) -> usize {
                    self.id
                }
                fn image_size_state(&self) -> &RenderImageSizeState {
                    &self.size
                }
                fn as_any(&self) -> &dyn std::any::Any {
                    self
                }
                fn retain_image(&self) -> Rc<dyn RenderImage> {
                    Self::new(self.id)
                }
            }
            let mut s = Scene::with_size(100.0, 100.0);
            s.register_named_image(1, "hero", ImgStub::new(111));
            s.register_named_image(2, "hero", ImgStub::new(222));
            s.scripts.unregister_image_asset(1, Some("hero"));
            s.scene3d.unregister_image_asset(1, Some("hero"));
            assert_eq!(
                s.scripts.image_identity_by_name("hero"),
                Some(222),
                "unregistering old owner must keep reassigned alias in ScriptTable"
            );
            assert_eq!(
                s.scene3d
                    .registry
                    .borrow()
                    .images
                    .get("hero")
                    .map(|i| i.image_identity()),
                Some(222),
                "unregistering old owner must keep reassigned alias in Scene3dTable"
            );
        }

        // 5. Creating `Scene3dEventSlot` (`63101`) under a non-`Scene3d` parent is rejected.
        {
            let mut s = Scene::with_size(100.0, 100.0);
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, TYPE_SCENE3D_EVENT_SLOT, Some(ObjectRef::Id(1)), None);
            let err = s
                .apply_command_buffer(&b.finish())
                .expect_err("Scene3dEventSlot under LayoutComponent must be rejected");
            assert!(
                matches!(
                    err,
                    ApplyError::Batch(ref e)
                        if matches!(
                            e.problem,
                            BatchProblem::RefusedKind {
                                kind: TYPE_SCENE3D_EVENT_SLOT,
                                ..
                            }
                        )
                ),
                "unexpected error: {err:?}"
            );
        }
    }

    #[test]
    fn round25_regressions() {
        use crate::nxcb::NxcbBuilder;
        use crate::player::{
            EngineDriver, EngineDriverRound, EngineFile, EnginePointerEvent, EngineStepInput,
            EngineWriter,
        };
        use crate::scene::Scene;
        use nux_kernels::css_layout::keys as css_keys;

        // 1. Deferred triggers queued while waiting for a missing script survive
        //    first-time script bytecode registration and fire once initialized.
        {
            let mut s = Scene::with_size(200.0, 200.0);
            let mut b1 = NxcbBuilder::new();
            b1.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b1.create(2, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
            b1.set_asset(
                ObjectRef::Id(2),
                PROP_SCENE3D_SCRIPT_ASSET_ID,
                "late_trig.luau",
            );
            b1.create(
                3,
                crate::script::TYPE_SCRIPT_INPUT_TRIGGER,
                Some(ObjectRef::Id(2)),
                None,
            );
            b1.set_text(
                ObjectRef::Id(3),
                crate::script::PROP_COMPONENT_NAME,
                "burst",
            );
            b1.set_unsigned(
                ObjectRef::Id(3),
                crate::script::PROP_CUSTOM_TRIGGER_VALUE,
                0,
            );
            s.apply_command_buffer(&b1.finish()).unwrap();

            // Queue trigger edge BEFORE script bytecode arrives.
            let mut b2 = NxcbBuilder::new();
            b2.set_unsigned(
                ObjectRef::Id(3),
                crate::script::PROP_CUSTOM_TRIGGER_VALUE,
                1,
            );
            s.apply_command_buffer(&b2.finish()).unwrap();

            // Now register script bytecode and step: queued trigger must run!
            let bc = compile_luau(
                r#"
                return function(scene)
                    return {
                        burst = function(self)
                            scene:emit("fired", true)
                        end,
                    }
                end
                "#,
            );
            s.register_script_bytecode(1, "late_trig.luau", bc);
            let out = s.step(0.0);
            assert!(
                out.script_events
                    .iter()
                    .any(|e| e.name == "fired" && e.payload == ScriptEventPayload::Bool(true)),
                "deferred trigger queued before script registration must survive and fire: {:?}",
                out.script_events
            );
        }

        // 2. Reusing a pointer ID whose earlier Scene3D capture missed its Up/Cancel
        //    cancels the stale capture so a new button press completes cleanly.
        {
            let mut s = Scene::with_size(200.0, 200.0);
            let bc = compile_luau(
                r#"
                return function(scene)
                    return {
                        pointerDown = function(self, ev)
                            ev:consume()
                        end,
                        pointerCancel = function(self, ev)
                            scene:emit("cancelled", true)
                        end,
                    }
                end
                "#,
            );
            s.register_script_bytecode(1, "cap.luau", bc);
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0);
            b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0);
            // Left half: Scene3D (0..100).
            b.create(
                3,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Id(1)),
                Some(ObjectRef::Id(2)),
            );
            b.create(4, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(3)), None);
            b.set_unsigned(ObjectRef::Id(4), css_keys::WIDTH_KIND, 1);
            b.set_number(ObjectRef::Id(4), css_keys::WIDTH_KIND + 1, 100.0);
            b.set_unsigned(ObjectRef::Id(4), css_keys::HEIGHT_KIND, 1);
            b.set_number(ObjectRef::Id(4), css_keys::HEIGHT_KIND + 1, 200.0);
            b.create(
                5,
                TYPE_SCENE3D,
                Some(ObjectRef::Id(3)),
                Some(ObjectRef::Id(4)),
            );
            b.set_unsigned(ObjectRef::Id(5), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            // Right half: pressable button (100..200, 0..200).
            b.create(
                6,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Id(1)),
                Some(ObjectRef::Id(3)),
            );
            b.create(7, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(6)), None);
            b.set_unsigned(ObjectRef::Id(7), css_keys::POSITION, 2); // Absolute
            b.set_unsigned(ObjectRef::Id(7), css_keys::INSET_TOP_KIND + 9, 1); // left
            b.set_number(ObjectRef::Id(7), css_keys::INSET_TOP_KIND + 10, 100.0);
            b.set_unsigned(ObjectRef::Id(7), css_keys::INSET_TOP_KIND, 1); // top
            b.set_number(ObjectRef::Id(7), css_keys::INSET_TOP_KIND + 1, 0.0);
            b.set_unsigned(ObjectRef::Id(7), css_keys::WIDTH_KIND, 1);
            b.set_number(ObjectRef::Id(7), css_keys::WIDTH_KIND + 1, 100.0);
            b.set_unsigned(ObjectRef::Id(7), css_keys::HEIGHT_KIND, 1);
            b.set_number(ObjectRef::Id(7), css_keys::HEIGHT_KIND + 1, 200.0);
            b.set_unsigned(ObjectRef::Id(7), css_keys::PRESSABLE, 1);
            s.apply_command_buffer(&b.finish()).unwrap();
            let _ = s.step(0.0);

            // Capture pointer 5 on Scene3D, then drop Up/Cancel and reuse pointer 5 on button.
            let cap = s.pointer_down_with_id(50.0, 50.0, 5);
            assert!(cap.script_captured.is_some());

            let btn_node = s.resolve_ref(ObjectRef::Id(6)).unwrap();
            let down_btn = s.pointer_down_with_id(150.0, 50.0, 5);
            assert_eq!(down_btn.pressed_node, Some(btn_node));
            let up_btn = s.pointer_up_with_id(150.0, 50.0, 5);
            assert_eq!(
                up_btn.clicked_node,
                Some(btn_node),
                "reused pointer ID must not stay trapped by stale Scene3D capture"
            );
            let out = s.step(0.0);
            assert!(
                out.script_events.iter().any(|e| e.name == "cancelled"),
                "stale capture must receive pointerCancel on pointer ID reuse"
            );
        }

        // 3. A driver fault in `EnginePlayer::step` must not commit audio publication
        //    or drop queued stop commands; a later healthy step delivers them cleanly.
        {
            struct FailOnceDriver {
                fail_next: Rc<Cell<bool>>,
            }
            impl EngineDriver for FailOnceDriver {
                fn drive(
                    &mut self,
                    _round: EngineDriverRound<'_>,
                    _scene: &mut EngineWriter<'_>,
                ) -> Result<(), String> {
                    if self.fail_next.replace(false) {
                        Err("simulated host fault".to_owned())
                    } else {
                        Ok(())
                    }
                }
            }
            let mut file = EngineFile::new_empty(200.0, 200.0).unwrap();
            let bc = compile_luau(
                r#"
                return function(scene)
                    local bgm = scene:audio("sfx/loop.mp3")
                    return {
                        init = function(self)
                            bgm:play({ loop = true })
                        end,
                        pointerDown = function(self, ev)
                            bgm:stop()
                            ev:consume()
                        end,
                    }
                end
                "#,
            );
            let (script_id, _) = file.register_script("fault_audio.luau", bc);
            let mut player = file.instantiate(0).unwrap();
            let fail_next = Rc::new(Cell::new(false));
            player.set_driver(Some(Box::new(FailOnceDriver {
                fail_next: Rc::clone(&fail_next),
            })));
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0);
            b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0);
            b.create(
                3,
                TYPE_SCENE3D,
                Some(ObjectRef::Id(1)),
                Some(ObjectRef::Id(2)),
            );
            b.set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, script_id);
            player.scene.apply_command_buffer(&b.finish()).unwrap();

            let s1 = player.step(&EngineStepInput::default()).unwrap();
            assert_eq!(s1.audio_commands.len(), 1);
            assert!(!s1.audio_commands[0].stop);
            let owner = s1.audio_commands[0].owner_id;

            // Tap triggers bgm:stop(), but driver faults during this step!
            fail_next.set(true);
            let err = player.step(&EngineStepInput {
                dt: 0.0,
                pointer_events: vec![EnginePointerEvent::Down {
                    x: 50.0,
                    y: 50.0,
                    pointer_id: 1,
                }],
                ..EngineStepInput::default()
            });
            assert!(err.is_err(), "expected simulated driver fault");

            // Next healthy step must still deliver the uncommitted stop command!
            let s3 = player.step(&EngineStepInput::default()).unwrap();
            assert_eq!(
                s3.audio_commands.len(),
                1,
                "uncommitted audio stop must survive driver fault and publish on next healthy step: {:?}",
                s3.audio_commands
            );
            assert!(s3.audio_commands[0].stop);
            assert_eq!(s3.audio_commands[0].owner_id, owner);
            assert_eq!(s3.audio_commands[0].path, "sfx/loop.mp3");
        }
    }

    #[test]
    fn round26_regressions() {
        use crate::scene::Scene;
        use nux_kernels::css_layout::keys as css_keys;

        // 1. Teardown audio stops must not consume the live audio command budget of a
        //    replacement controller on the same Scene3D node.
        {
            let mut s = Scene::with_size(200.0, 200.0);
            let old_bc = compile_luau(
                r#"
                return function(scene)
                    local next_idx = 1
                    return {
                        advance = function(self, dt)
                            if next_idx > 256 then
                                return false
                            end
                            for _ = 1, 16 do
                                scene:audio("sfx/old_" .. tostring(next_idx) .. ".mp3"):play({ loop = true })
                                next_idx = next_idx + 1
                            end
                            return next_idx <= 256
                        end,
                    }
                end
                "#,
            );
            let new_bc = compile_luau(
                r#"
                return function(scene)
                    return {
                        init = function(self)
                            scene:audio("sfx/fresh.mp3"):play()
                        end,
                    }
                end
                "#,
            );
            s.register_script_bytecode(1, "old.luau", old_bc);
            s.register_script_bytecode(2, "new.luau", new_bc);

            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0);
            b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0);
            b.create(
                3,
                TYPE_SCENE3D,
                Some(ObjectRef::Id(1)),
                Some(ObjectRef::Id(2)),
            );
            b.set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            s.apply_command_buffer(&b.finish()).unwrap();

            let mut total_published = 0usize;
            let mut old_owner = 0u64;
            for _ in 0..16 {
                let r = s.step(1.0 / 60.0);
                assert_eq!(r.audio_commands.len(), MAX_SCENE3D_AUDIO_CMDS_PER_CALLBACK);
                old_owner = r.audio_commands[0].owner_id;
                total_published += r.audio_commands.len();
            }
            assert_eq!(total_published, MAX_PENDING_SCENE3D_AUDIO);

            // Replace scriptAssetId on the same node; 256 teardown stops must not starve
            // the replacement controller's initial play command.
            let mut b2 = NxcbBuilder::new();
            b2.set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, 2);
            s.apply_command_buffer(&b2.finish()).unwrap();

            let r2 = s.step(0.0);
            let sid = s
                .scene3d
                .entry_for_node(s.resolve_ref(ObjectRef::Id(3)).unwrap())
                .unwrap();
            assert!(
                s.scene3d.entry(sid).unwrap().last_error.is_none(),
                "replacement controller must not hit audio queue overflow: {:?}",
                s.scene3d.entry(sid).unwrap().last_error
            );
            assert_eq!(
                r2.audio_commands.len(),
                MAX_PENDING_SCENE3D_AUDIO + 1,
                "expected 256 teardown stops + 1 replacement play"
            );
            assert!(
                r2.audio_commands[..MAX_PENDING_SCENE3D_AUDIO]
                    .iter()
                    .all(|c| c.stop && c.owner_id == old_owner),
                "teardown stops for old owner must publish first"
            );
            let last = r2.audio_commands.last().unwrap();
            assert!(!last.stop);
            assert_ne!(last.owner_id, old_owner);
            assert_eq!(last.path, "sfx/fresh.mp3");
        }

        // 2. Retiring a Scene3D node before step() must drop unpublished ScriptEvents
        //    already staged in Scene::pending_ordered_reports.
        {
            let mut s = Scene::with_size(200.0, 200.0);
            let bc = compile_luau(
                r#"
                return function(scene)
                    return {
                        pointerDown = function(self, ev)
                            scene:emit("stale", 42)
                            ev:consume()
                        end,
                    }
                end
                "#,
            );
            s.register_script_bytecode(1, "emit_then_retire.luau", bc);
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0);
            b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0);
            b.create(
                3,
                TYPE_SCENE3D,
                Some(ObjectRef::Id(1)),
                Some(ObjectRef::Id(2)),
            );
            b.set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            s.apply_command_buffer(&b.finish()).unwrap();

            let _ = s.step(0.0);
            let _ = s.pointer_down_with_id(50.0, 50.0, 1);

            let mut del = NxcbBuilder::new();
            del.drop_element(ObjectRef::Id(1));
            s.apply_command_buffer(&del.finish()).unwrap();

            let out = s.step(0.0);
            assert!(
                out.script_events.is_empty(),
                "retiring Scene3D node must drop unpublished script events: {:?}",
                out.script_events
            );
            assert!(
                out.ordered_reports.is_empty(),
                "retiring Scene3D node must drop unpublished ordered reports: {:?}",
                out.ordered_reports
            );
        }

        // 3. Spatial queries must reject missing/invalid arguments instead of substituting
        //    default origin/direction/maxDist/mask values.
        {
            let mut s = Scene::with_size(200.0, 200.0);
            let bc = compile_luau(
                r#"
                return function(scene)
                    return {
                        init = function(self)
                            local e = scene:spawn(Mesh3D.box(1, 1, 1), {
                                position = vector.create(0, 0, 0),
                                collider = "box",
                                tag = "origin_box",
                            })
                            local _ = e

                            -- Invalid required/optional args must miss or return empty tables.
                            assert(not scene:raycast().hit, "missing args raycast")
                            assert(not scene:raycast(vector.create(0/0, 0, 0), vector.create(0, 0, -1)).hit, "NaN origin")
                            assert(not scene:raycast(vector.create(0, 0, 2), vector.create(0, 0, 0/0)).hit, "NaN dir")
                            assert(not scene:raycast({ x = 0, y = 0, z = 0/0 }, vector.create(0, 0, -1)).hit, "NaN table z")
                            assert(not scene:raycast(vector.create(0, 0, 2), vector.create(0, 0, -1), 0/0).hit, "NaN maxDist")
                            assert(not scene:raycast(vector.create(0, 0, 2), vector.create(0, 0, -1), -1).hit, "neg maxDist")
                            assert(not scene:raycast(vector.create(0, 0, 2), vector.create(0, 0, -1), 10, 0/0).hit, "NaN mask")
                            assert(not scene:raycast(vector.create(0, 0, 2), vector.create(0, 0, -1), 10, "bad").hit, "string mask")
                            assert(not scene:raycast(vector.create(0, 0, 2), vector.create(0, 0, -1), 10, -1).hit, "neg mask")
                            assert(scene:raycast(vector.create(0, 0, 2), vector.create(0, 0, -1), nil, nil).hit, "nil optionals default")

                            assert(#scene:raycastAll() == 0, "missing args raycastAll")
                            assert(#scene:raycastAll(vector.create(0, 0, 2), vector.create(0, 0, -1), 0/0) == 0, "NaN raycastAll maxDist")
                            assert(#scene:raycastAll(vector.create(0, 0, 2), vector.create(0, 0, -1), 10, "bad") == 0, "bad raycastAll mask")
                            assert(#scene:raycastAll(vector.create(0, 0, 2), vector.create(0, 0, -1)) == 1, "valid raycastAll")

                            assert(#scene:overlapSphere() == 0, "missing args overlapSphere")
                            assert(#scene:overlapSphere(vector.create(0, 0, 0), -1) == 0, "neg radius")
                            assert(#scene:overlapSphere(vector.create(0, 0, 0), 1, 0/0) == 0, "NaN sphere mask")
                            assert(#scene:overlapSphere(vector.create(0, 0, 0), 1) == 1, "valid overlapSphere")

                            assert(#scene:overlapAabb() == 0, "missing args overlapAabb")
                            assert(#scene:overlapAabb(vector.create(-1, -1, -1)) == 0, "missing max overlapAabb")
                            assert(#scene:overlapAabb(vector.create(-1, -1, -1), vector.create(1, 1, 1), 0/0) == 0, "NaN aabb mask")
                            assert(#scene:overlapAabb(vector.create(-1, -1, -1), vector.create(1, 1, 1)) == 1, "valid overlapAabb")

                            scene:emit("spatial_ok", true)
                        end,
                    }
                end
                "#,
            );
            s.register_script_bytecode(1, "spatial_invalid.luau", bc);
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0);
            b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0);
            b.create(
                3,
                TYPE_SCENE3D,
                Some(ObjectRef::Id(1)),
                Some(ObjectRef::Id(2)),
            );
            b.set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            s.apply_command_buffer(&b.finish()).unwrap();

            let out = s.step(0.0);
            let sid = s
                .scene3d
                .entry_for_node(s.resolve_ref(ObjectRef::Id(3)).unwrap())
                .unwrap();
            assert!(
                s.scene3d.entry(sid).unwrap().last_error.is_none(),
                "spatial validation assertions failed: {:?}",
                s.scene3d.entry(sid).unwrap().last_error
            );
            assert!(
                out.script_events
                    .iter()
                    .any(|e| e.name == "spatial_ok" && e.payload == ScriptEventPayload::Bool(true))
            );
        }

        // 4. Syncing a non-Material3D shader sharing the same display name as an active
        //    Material3D shader must preserve the live Material3D and input bindings.
        {
            let mut s = Scene::with_size(200.0, 200.0);
            let make_shader = |asset_id: u32, name: &str, hook_kind: ShaderHookKind| {
                crate::shader::RegisteredShaderAsset {
                    asset_id,
                    name: name.to_owned(),
                    artifact_bytes: std::sync::Arc::from([0u8; 4]),
                    provenance: None,
                    interface: nux_render_api::ShaderInterface {
                        hook_kind,
                        geometry: nux_render_api::ShaderGeometryKind::Quad,
                        material_flags: Material3dFlags::default(),
                        reads: nux_render_api::ShaderReadFlags::default(),
                        ubo_size: 0,
                        fields: Vec::new(),
                        textures: Vec::new(),
                        passes: Vec::new(),
                    },
                }
            };
            s.scene3d
                .sync_shader_asset(make_shader(10, "glow", ShaderHookKind::Material3d));
            s.scene3d
                .sync_shader_asset(make_shader(30, "old", ShaderHookKind::Material3d));

            let bc = compile_luau(
                r#"
                return function(scene)
                    return {
                        init = function(self)
                            local m_glow = scene:material("glow")
                            local m_old = scene:material("old")
                            assert(m_glow ~= nil and m_old ~= nil)
                            self._m_glow = m_glow
                            self._m_old = m_old
                        end,
                    }
                end
                "#,
            );
            s.register_script_bytecode(1, "mat_name_collision.luau", bc);
            let mut b = NxcbBuilder::new();
            b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
            b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0);
            b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
            b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0);
            b.create(
                3,
                TYPE_SCENE3D,
                Some(ObjectRef::Id(1)),
                Some(ObjectRef::Id(2)),
            );
            b.set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, 1);
            b.create(
                4,
                crate::script::TYPE_SCRIPT_INPUT_MATERIAL3D,
                Some(ObjectRef::Id(3)),
                None,
            );
            b.set_text(
                ObjectRef::Id(4),
                crate::script::PROP_COMPONENT_NAME,
                "boundMat",
            );
            b.set_asset(
                ObjectRef::Id(4),
                crate::script::PROP_SCRIPT_INPUT_MATERIAL3D_ASSET_ID,
                "glow",
            );
            s.apply_command_buffer(&b.finish()).unwrap();
            let _ = s.step(0.0);

            let sid = s
                .scene3d
                .entry_for_node(s.resolve_ref(ObjectRef::Id(3)).unwrap())
                .unwrap();
            // Register an unrelated Surface shader with the same name "glow".
            assert!(
                !s.scene3d
                    .sync_shader_asset(make_shader(20, "glow", ShaderHookKind::Surface)),
                "unrelated surface shader sharing name must be ignored by Scene3D"
            );
            // Replace Material3D #30 ("old") with a Surface shader named "glow":
            // "old" must detach, while "glow" (still owned by Material3D #10) stays intact!
            assert!(
                s.scene3d
                    .sync_shader_asset(make_shader(30, "glow", ShaderHookKind::Surface))
            );
            let e = s.scene3d.entry(sid).unwrap();
            assert!(e.last_error.is_none());
            let w = e.world.borrow();
            let glow_mats: Vec<_> = w
                .materials
                .iter()
                .filter(|m| m.alive && m.shader_ref == ScriptAssetRef::Name("glow".to_owned()))
                .collect();
            assert_eq!(
                glow_mats.len(),
                2,
                "expected input-owned + scene:material glow handles"
            );
            assert!(
                glow_mats.iter().all(|m| m.shader_asset_id == 10),
                "unrelated surface shaders named 'glow' must not detach Material3D #10"
            );
            let old_mats: Vec<_> = w
                .materials
                .iter()
                .filter(|m| m.alive && m.shader_ref == ScriptAssetRef::Name("old".to_owned()))
                .collect();
            assert_eq!(old_mats.len(), 1);
            assert_eq!(
                old_mats[0].shader_asset_id,
                u32::MAX,
                "replaced Material3D #30 ('old') must still detach"
            );
        }
    }

    #[test]
    fn glb_bakes_once_across_validated_registration_multiple_scenes_and_skips_2d_scenes() {
        use crate::model3d::{
            PROP_MODEL3D_ASSET_ID, TYPE_MODEL3D, glb_bake_count, reset_glb_bake_count,
        };
        use crate::player::{EngineFile, EngineStepInput};

        let glb = minimal_test_glb();
        let mut file = EngineFile::new_empty(400.0, 400.0).expect("empty file");
        reset_glb_bake_count();

        // Invalid bytes fail validation cleanly and mutate nothing.
        assert!(file.register_model3d_validated("bad.glb", b"not-a-glb".to_vec()).is_err());
        assert!(!file.has_model3d("bad.glb"));

        // Validated registration parses & bakes the GLB once.
        reset_glb_bake_count();
        let (asset_id, is_new) = file
            .register_model3d_validated("hero.glb", glb.clone())
            .expect("register hero.glb");
        assert!(is_new);
        assert_eq!(
            glb_bake_count(),
            1,
            "register_model3d_validated must bake GLB exactly once"
        );

        // Re-registering identical bytes reuses the cached bake without re-baking.
        let (same_id, is_new_again) = file
            .register_model3d_validated("hero.glb", glb.clone())
            .expect("re-register identical hero.glb");
        assert_eq!(same_id, asset_id);
        assert!(!is_new_again);
        assert_eq!(
            glb_bake_count(),
            1,
            "re-registering identical GLB bytes must reuse cached bake"
        );

        // Scene 1: pure 2D scene with no <model3d> or <scene3d> skips model sync entirely.
        let mut player_2d = file.instantiate(0).expect("2d scene");
        let _ = player_2d.step(&EngineStepInput::default()).expect("2d step");
        assert!(
            player_2d.scene.models.registered_asset(asset_id).is_none(),
            "2D-only scene must skip syncing GLB models"
        );
        assert_eq!(glb_bake_count(), 1);

        // Scene 2: mounts <model3d> via NXCB after instantiate -> lazily syncs cached Arc<BakedModel3d>.
        let mut model3d_batch = NxcbBuilder::new();
        model3d_batch.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
        model3d_batch.create(2, TYPE_MODEL3D, Some(ObjectRef::Id(1)), None);
        model3d_batch.set_asset(ObjectRef::Id(2), PROP_MODEL3D_ASSET_ID, "hero.glb");
        let model3d_nxcb = model3d_batch.finish();

        let mut player_model = file.instantiate(0).expect("model3d scene");
        player_model
            .apply_command_buffer(&model3d_nxcb)
            .expect("apply model3d");
        let _ = player_model
            .step(&EngineStepInput::default())
            .expect("model3d step");
        let reg_a = player_model
            .scene
            .models
            .registered_asset(asset_id)
            .expect("model3d scene synced asset")
            .clone();

        // Scene 3: mounts <scene3d> that guards `scene:model("hero.glb")` inside `pcall`
        // during `init()`. Because models must sync strictly BEFORE Scene3D controllers
        // initialize, `pcall` succeeds on the very first boot (1 VM boot total) and shares
        // the exact same Arc<Model> & Arc<BakedScene>.
        use luau_bindings::{reset_scene3d_vm_boot_counts, scene3d_vm_boot_counts};
        let luau = r#"
            return function(scene)
                return {
                    init = function(self)
                        local ok, m = pcall(function()
                            return scene:model("hero.glb")
                        end)
                        if ok and m ~= nil then
                            scene:spawn(m)
                            scene:emit("mounted", 1)
                        else
                            scene:emit("missing", 1)
                        end
                    end,
                }
            end
        "#;
        let mut enveloped = vec![0u8];
        enveloped.extend_from_slice(&compile_luau(luau));
        let (script_id, _) = file.register_script("s3d.luau", enveloped);

        reset_scene3d_vm_boot_counts();
        let mut player_s3d = file.instantiate(0).expect("scene3d scene");
        player_s3d
            .apply_command_buffer(&build_scene3d_box_batch(script_id, false))
            .expect("apply scene3d");
        let step_out = player_s3d
            .step(&EngineStepInput::default())
            .expect("scene3d step");
        assert!(
            step_out.script_events.iter().any(|e| e.name == "mounted"),
            "Scene3D controller calling pcall(scene:model) in init() must see GLB on first boot: {:?}",
            step_out.script_events
        );
        assert!(
            !step_out.script_events.iter().any(|e| e.name == "missing"),
            "Scene3D init() must not observe missing GLB before sync"
        );
        assert_eq!(
            scene3d_vm_boot_counts(),
            (0, 1),
            "Scene3D controller must initialize cleanly in a single VM boot without retry"
        );
        let reg_b = player_s3d
            .scene
            .models
            .registered_asset(asset_id)
            .expect("scene3d scene synced asset")
            .clone();

        // Scene 3b: artboard with `init_nxcb` containing `<scene3d>` also syncs GLB strictly
        // before controller `init()` runs during `instantiate()`.
        let mut s3d_def = crate::player::EngineArtboardDef::empty("s3d_init", 400.0, 400.0);
        s3d_def.init_nxcb = build_scene3d_box_batch(script_id, false);
        let mut init_file = EngineFile::from_artboards(vec![s3d_def]);
        init_file
            .register_model3d_validated("hero.glb", glb.clone())
            .expect("register hero.glb on init_file");
        let mut enveloped_init = vec![0u8];
        enveloped_init.extend_from_slice(&compile_luau(luau));
        init_file.register_script_with_id(script_id, "s3d.luau", enveloped_init);
        reset_scene3d_vm_boot_counts();
        let mut player_init_nxcb = init_file.instantiate(0).expect("instantiate init_nxcb");
        let init_step = player_init_nxcb
            .step(&EngineStepInput::default())
            .expect("init_nxcb step");
        assert!(
            init_step.script_events.iter().any(|e| e.name == "mounted"),
            "init_nxcb Scene3D controller must see GLB during instantiate(): {:?}",
            init_step.script_events
        );
        assert_eq!(scene3d_vm_boot_counts(), (0, 1));

        // Reset bake count check to original `file` (which baked once before `init_file` baked once).
        assert_eq!(glb_bake_count(), 2);

        // Scene 4: second <model3d> scene (simulating a subscene / sibling screen) on `file`.
        let mut player_sub = file.instantiate(0).expect("subscene");
        player_sub
            .apply_command_buffer(&model3d_nxcb)
            .expect("apply subscene");
        let reg_c = player_sub
            .scene
            .models
            .registered_asset(asset_id)
            .expect("subscene synced asset")
            .clone();

        // Scene 5: standalone `EngineFile::sync_into_scene(&mut scene)` before applying NXCB
        // must eagerly sync models so standalone scenes see GLBs without an EnginePlayer.
        let mut standalone = Scene::with_size(400.0, 400.0);
        file.sync_into_scene(&mut standalone);
        assert!(
            standalone.models.registered_asset(asset_id).is_some(),
            "explicit EngineFile::sync_into_scene must sync models for standalone scenes"
        );
        standalone
            .apply_command_buffer(&model3d_nxcb)
            .expect("standalone apply model3d");
        let reg_d = standalone
            .models
            .registered_asset(asset_id)
            .expect("standalone synced asset")
            .clone();

        assert_eq!(
            glb_bake_count(),
            2,
            "GLB baking must not re-run across multiple scenes, subscenes, or standalone syncs"
        );
        assert!(std::sync::Arc::ptr_eq(&reg_a.model, &reg_b.model));
        assert!(std::sync::Arc::ptr_eq(&reg_a.baked, &reg_b.baked));
        assert!(std::sync::Arc::ptr_eq(&reg_a.baked_bytes, &reg_b.baked_bytes));
        assert!(std::sync::Arc::ptr_eq(&reg_a.baked, &reg_c.baked));
        assert!(std::sync::Arc::ptr_eq(&reg_a.baked, &reg_d.baked));
    }

    #[test]
    fn scene3d_script_loading_avoids_throwaway_probe_vms_while_preserving_refusals() {
        use luau_bindings::{reset_scene3d_vm_boot_counts, scene3d_vm_boot_counts};

        let pure_s3d = compile_luau(
            r#"
            return function(scene)
                local e = scene:spawn(Mesh3D.box(1, 1, 1))
                return {
                    init = function(self)
                        e:setPosition(0, 1, 0)
                        scene:emit("ready", true)
                    end,
                }
            end
            "#,
        );
        let mut pure_enveloped = vec![0u8];
        pure_enveloped.extend_from_slice(&pure_s3d);

        reset_scene3d_vm_boot_counts();
        let summary = Scene3dTable::inspect_enveloped_script_bytecode(&pure_enveloped)
            .expect("pure Scene3D summary");
        assert!(summary.main_returns_pure_closure);
        assert!(summary.references_scene3d_globals);
        assert!(Scene3dTable::validate_scene3d_enveloped_module(
            "pure.luau",
            &pure_enveloped
        ));
        assert!(crate::script::ScriptTable::validate_bytecode(&pure_enveloped));
        assert_eq!(
            Scene3dTable::decode_script_bytecode(&pure_enveloped),
            pure_s3d
        );
        assert_eq!(
            scene3d_vm_boot_counts(),
            (0, 0),
            "inspect/validate/decode for pure-closure Scene3D script must boot zero throwaway VMs"
        );

        let mut scene = Scene::with_size(200.0, 200.0);
        scene.register_script_bytecode(1, "pure.luau", pure_enveloped.clone());
        scene
            .apply_command_buffer(&build_scene3d_box_batch(1, false))
            .expect("apply");
        let rep = scene.step(0.0);
        assert!(rep.script_events.iter().any(|e| e.name == "ready"));
        assert_eq!(
            scene3d_vm_boot_counts(),
            (0, 1),
            "mounting one pure-closure Scene3D node must boot exactly 1 Luau VM total"
        );

        // Invalid bytecode & truncated signed envelopes fail with zero VM boots.
        reset_scene3d_vm_boot_counts();
        assert!(Scene3dTable::inspect_enveloped_script_bytecode(&[]).is_err());
        assert!(Scene3dTable::inspect_enveloped_script_bytecode(&[0, 0xff, 0xfe]).is_err());
        assert!(Scene3dTable::inspect_enveloped_script_bytecode(&[0x80, 0x01, 0x02]).is_err());
        assert!(!Scene3dTable::validate_scene3d_enveloped_module(
            "bad.luau",
            &[0, 0xff, 0xfe]
        ));
        assert!(!crate::script::ScriptTable::validate_bytecode(&[0, 0xff, 0xfe]));

        // A pure-closure chunk whose child proto contains an out-of-range register
        // (`MOVE R0, R9` with `maxstacksize = 2`) must be rejected by structural
        // validation with zero VM boots and must not overwrite a valid registration.
        let mut bad_child_raw = vec![
            3u8, 0, 2, // v3, 0 strings, 2 protos
            2, 0, 0, 0, 2, // proto 0: maxstacksize=2, sizecode=2
        ];
        const OP_MOVE: u32 = 6;
        const OP_RETURN: u32 = 22;
        const OP_DUPCLOSURE: u32 = 64;
        let bad_move: u32 = OP_MOVE | (9u32 << 16);
        let ret0: u32 = OP_RETURN | (1u32 << 16);
        bad_child_raw.extend_from_slice(&bad_move.to_le_bytes());
        bad_child_raw.extend_from_slice(&ret0.to_le_bytes());
        bad_child_raw.extend_from_slice(&[
            0, 0, 0, 0, 0, 0, // proto 0 k/p/debug
            2, 0, 0, 0, 2, // proto 1 (main): maxstacksize=2, sizecode=2
        ]);
        let dupclosure: u32 = OP_DUPCLOSURE;
        let ret1: u32 = OP_RETURN | (2u32 << 16);
        bad_child_raw.extend_from_slice(&dupclosure.to_le_bytes());
        bad_child_raw.extend_from_slice(&ret1.to_le_bytes());
        bad_child_raw.extend_from_slice(&[
            1, 6, 0, // sizek=1, CONSTANT_CLOSURE(6), fid=0
            0, 0, 0, 0, 0, // sizep..debug
            1, // main=1
        ]);
        let mut bad_child_env = vec![0u8];
        bad_child_env.extend_from_slice(&bad_child_raw);
        assert!(Scene3dTable::inspect_enveloped_script_bytecode(&bad_child_env).is_err());
        assert!(!Scene3dTable::validate_scene3d_enveloped_module(
            "bad_child.luau",
            &bad_child_env
        ));
        assert!(!crate::script::ScriptTable::validate_bytecode(&bad_child_env));
        assert_eq!(
            scene3d_vm_boot_counts(),
            (0, 0),
            "invalid bytecode refusals must require zero Luau VM boots"
        );

        // Non-trivial module-scope code (e.g. `Quat` at module scope or throwing module)
        // still validates/rejects faithfully.
        let throwing = compile_luau(r#"local _ = Quat; error("module boom")"#);
        let mut throwing_env = vec![0u8];
        throwing_env.extend_from_slice(&throwing);
        let throwing_summary =
            Scene3dTable::inspect_enveloped_script_bytecode(&throwing_env).expect("parses");
        assert!(!throwing_summary.main_returns_pure_closure);
        assert!(throwing_summary.references_scene3d_globals);
        assert!(!Scene3dTable::validate_scene3d_enveloped_module(
            "throw.luau",
            &throwing_env
        ));

        let canvas_table = compile_luau(r#"return { draw = function() end }"#);
        let mut canvas_table_env = vec![0u8];
        canvas_table_env.extend_from_slice(&canvas_table);
        assert!(!Scene3dTable::validate_scene3d_enveloped_module(
            "canvas_tbl.luau",
            &canvas_table_env
        ));

        // Pure factory chunk with a 33 MiB string exceeds the 32 MiB hardened VM
        // heap limit (while staying below the 64 MiB bytecode size limit) and must
        // be rejected rather than taking the zero-VM fast path.
        let huge_str_len: usize = 33 * 1024 * 1024;
        let mut huge_raw = Vec::with_capacity(huge_str_len + 64);
        huge_raw.push(3u8); // v3
        huge_raw.push(1u8); // string_count = 1
        // varint(33 * 1024 * 1024)
        let mut rem = huge_str_len as u32;
        loop {
            let mut b = (rem & 0x7f) as u8;
            rem >>= 7;
            if rem != 0 {
                b |= 0x80;
            }
            huge_raw.push(b);
            if rem == 0 {
                break;
            }
        }
        huge_raw.resize(huge_raw.len() + huge_str_len, b'a');
        huge_raw.extend_from_slice(&[
            2, // proto_count = 2
            2, 0, 0, 0, 1, // proto 0: maxstacksize=2, sizecode=1
        ]);
        huge_raw.extend_from_slice(&ret0.to_le_bytes());
        huge_raw.extend_from_slice(&[
            0, 0, 0, 0, 0, 0, // proto 0 k/p/debug
            2, 0, 0, 0, 2, // proto 1 (main)
        ]);
        huge_raw.extend_from_slice(&dupclosure.to_le_bytes());
        huge_raw.extend_from_slice(&ret1.to_le_bytes());
        huge_raw.extend_from_slice(&[1, 6, 0, 0, 0, 0, 0, 0, 1]);
        let mut huge_env = Vec::with_capacity(huge_raw.len() + 1);
        huge_env.push(0u8);
        huge_env.extend_from_slice(&huge_raw);
        let huge_summary =
            Scene3dTable::inspect_enveloped_script_bytecode(&huge_env).expect("parses");
        assert!(huge_summary.main_returns_pure_closure);
        assert!(!huge_summary.fits_hardened_vm_zero_boot);
        assert!(!crate::script::ScriptTable::validate_bytecode(&huge_env));
        assert!(!Scene3dTable::validate_scene3d_enveloped_module(
            "huge.luau",
            &huge_env
        ));

        // Oversized chunk name exceeding the 32 MiB hardened VM memory budget must
        // bypass zero-VM admission and fail cleanly when `Vm::load` interns it.
        let oversized_name = "n".repeat(crate::script::DEFAULT_SCRIPT_VM_MEMORY_BYTES);
        assert!(
            !summary.fits_hardened_vm_zero_boot_for_name(&oversized_name),
            "chunk name length must be accounted for in zero-VM load-heap admission"
        );
        assert!(
            !Scene3dTable::validate_scene3d_enveloped_module(&oversized_name, &pure_enveloped),
            "oversized chunk name must be rejected by Scene3dTable::validate_scene3d_enveloped_module"
        );
    }

    #[test]
    fn lazy_sync_replaces_superseded_script_preserves_batch_revision_and_respects_retired_models() {
        use crate::model3d::{
            PROP_MODEL3D_ASSET_ID, TYPE_MODEL3D, glb_bake_count, reset_glb_bake_count,
        };
        use crate::player::{EngineFile, EngineStepInput};

        let glb = minimal_test_glb();

        // 1. Replacing a waiting Scene3D script AND registering its missing GLB
        //    before the next NXCB batch must sync the replacement script first so
        //    the superseded v1 controller never runs.
        let v1_luau = r#"
            return function(scene)
                return {
                    init = function(self)
                        local m = scene:model("late.glb")
                        scene:spawn(m)
                        scene:emit("v1_init", 1)
                    end,
                }
            end
        "#;
        let v2_luau = r#"
            return function(scene)
                return {
                    init = function(self)
                        local m = scene:model("late.glb")
                        scene:spawn(m)
                        scene:emit("v2_init", 2)
                    end,
                }
            end
        "#;
        let mut v1_env = vec![0u8];
        v1_env.extend_from_slice(&compile_luau(v1_luau));
        let mut v2_env = vec![0u8];
        v2_env.extend_from_slice(&compile_luau(v2_luau));

        let mut file = EngineFile::new_empty(400.0, 400.0).expect("empty file");
        let (sid, _) = file.register_script("ctrl.luau", v1_env);
        let mut player = file.instantiate(0).expect("instantiate");
        player
            .apply_command_buffer(&build_scene3d_box_batch(sid, false))
            .expect("apply scene3d with missing late.glb");
        let s0 = player.step(&EngineStepInput::default()).expect("step 0");
        assert!(
            !s0.script_events.iter().any(|e| e.name == "v1_init"),
            "v1 must wait while late.glb is missing"
        );

        // Replace script with v2 AND register late.glb before next command buffer.
        file.register_script("ctrl.luau", v2_env);
        file.register_model3d_validated("late.glb", glb.clone())
            .expect("register late.glb");

        // Apply an empty batch (triggering lazy sync) followed by step: only v2 must run!
        let empty_batch = NxcbBuilder::new().finish();
        let receipt_after = player
            .apply_command_buffer(&empty_batch)
            .expect("apply empty batch");
        assert_eq!(
            receipt_after.revision,
            player.scene.revision(),
            "lazy sync inside apply_command_buffer must not drift scene revision past receipt"
        );
        let s1 = player.step(&EngineStepInput::default()).expect("step 1");
        assert!(
            !s1.script_events.iter().any(|e| e.name == "v1_init"),
            "superseded v1 controller must never initialize after script replacement: {:?}",
            s1.script_events
        );
        assert!(
            s1.script_events.iter().any(|e| e.name == "v2_init"),
            "replacement v2 controller must initialize cleanly: {:?}",
            s1.script_events
        );

        // 2. Batch receipt revision consistency on first model-creation batch and
        //    immediate empty follow-up batch, PLUS skipping GLB bake after last model retires.
        let mut file2 = EngineFile::new_empty(400.0, 400.0).expect("file2");
        file2
            .register_model3d_validated("hero.glb", glb.clone())
            .expect("register hero.glb");
        let mut player2 = file2.instantiate(0).expect("player2");

        let mut create_model = NxcbBuilder::new();
        create_model.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
        create_model.create(2, TYPE_MODEL3D, Some(ObjectRef::Id(1)), None);
        create_model.set_asset(ObjectRef::Id(2), PROP_MODEL3D_ASSET_ID, "hero.glb");
        let r1 = player2
            .apply_command_buffer(&create_model.finish())
            .expect("create model3d");
        assert_eq!(
            r1.revision,
            player2.scene.revision(),
            "model-creation batch receipt revision must equal scene.revision()"
        );
        let r2 = player2
            .apply_command_buffer(&empty_batch)
            .expect("empty follow-up batch");
        assert_eq!(
            r2.revision, r1.revision,
            "empty batch following lazy model sync must not report a revision change"
        );
        assert!(player2.scene.has_live_3d_nodes());

        // Drop the model's layout subtree -> player2 is now 2D-only again.
        let mut drop_model = NxcbBuilder::new();
        drop_model.drop_element(ObjectRef::Id(1));
        player2
            .apply_command_buffer(&drop_model.finish())
            .expect("drop model subtree");
        assert!(
            !player2.scene.has_live_3d_nodes(),
            "retiring the last <model3d> node must mark the scene 2D-only"
        );

        // Register a new unbaked GLB (lazy bake) and step player2 -> must NOT bake!
        reset_glb_bake_count();
        file2.register_model3d("unbaked_later.glb", glb.clone());
        let _ = player2
            .step(&EngineStepInput::default())
            .expect("step after retiring last model");
        assert_eq!(
            glb_bake_count(),
            0,
            "retired <model3d> slots must not trigger baking/syncing late GLB registrations"
        );

        // 3. Static `<model3d>` waiting on a late GLB must bump scene revision (and
        //    receipt.revision) when lazy sync registers the newly arrived GLB during an
        //    empty command batch so redraw invalidation (`runtime_dirty`) fires.
        let mut file3 = EngineFile::new_empty(400.0, 400.0).expect("file3");
        let mut player3 = file3.instantiate(0).expect("player3");
        let mut static_model = NxcbBuilder::new();
        static_model.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
        static_model.create(2, TYPE_MODEL3D, Some(ObjectRef::Id(1)), None);
        static_model.set_asset(ObjectRef::Id(2), PROP_MODEL3D_ASSET_ID, "static_late.glb");
        let r_before = player3
            .apply_command_buffer(&static_model.finish())
            .expect("create waiting static model");
        let rev_before = player3.scene.revision();
        assert_eq!(r_before.revision, rev_before);

        file3
            .register_model3d_validated("static_late.glb", glb.clone())
            .expect("register static_late.glb");
        let r_late = player3
            .apply_command_buffer(&empty_batch)
            .expect("empty batch syncs late static model");
        assert!(
            r_late.revision > rev_before,
            "late GLB synced during empty batch must advance revision for redraw invalidation"
        );
        assert_eq!(r_late.revision, player3.scene.revision());

        // 6. Empty driver batch that triggers lazy GLB sync + Scene3D init must mark
        //    `EngineWriter::wrote()` and settle in the same driver round.
        let mut file6 = EngineFile::new_empty(400.0, 400.0).expect("file6");
        let (sid6, _) = file6.register_script("driver_late.luau", {
            let mut env = vec![0u8];
            env.extend_from_slice(&compile_luau(
                r#"
                return function(scene)
                    return {
                        init = function(self)
                            local m = scene:model("driver_late.glb")
                            scene:spawn(m)
                            scene:emit("driver_settled", 1)
                        end,
                    }
                end
                "#,
            ));
            env
        });
        let mut player6 = file6.instantiate(0).expect("player6");
        player6
            .apply_command_buffer(&build_scene3d_box_batch(sid6, false))
            .expect("create scene3d waiting on driver_late.glb");
        let _ = player6
            .step(&EngineStepInput::default())
            .expect("step before driver_late.glb");
        // Register the late GLB inside driver round 0 and apply an empty batch to
        // exercise lazy sync settling in the same driver round.
        let wrote_flag = std::rc::Rc::new(std::cell::Cell::new(false));
        struct MidStepGlbDriver {
            ran: bool,
            file: EngineFile,
            glb: Vec<u8>,
            wrote_flag: std::rc::Rc<std::cell::Cell<bool>>,
            empty_batch: Vec<u8>,
        }
        impl crate::player::EngineDriver for MidStepGlbDriver {
            fn drive(
                &mut self,
                round: crate::player::EngineDriverRound<'_>,
                writer: &mut crate::player::EngineWriter<'_>,
            ) -> Result<(), String> {
                if round.index == 0 && !self.ran {
                    self.ran = true;
                    self.file
                        .register_model3d_validated("driver_late.glb", self.glb.clone())
                        .expect("register driver_late.glb mid-round");
                    writer
                        .apply_command_buffer(&self.empty_batch)
                        .map_err(|e| format!("{e:?}"))?;
                    self.wrote_flag.set(writer.wrote());
                }
                Ok(())
            }
        }
        player6.set_driver(Some(Box::new(MidStepGlbDriver {
            ran: false,
            file: file6.clone(),
            glb: minimal_test_glb(),
            wrote_flag: std::rc::Rc::clone(&wrote_flag),
            empty_batch: empty_batch.clone(),
        })));
        let s6 = player6
            .step(&EngineStepInput::default())
            .expect("step with mid-round GLB + empty batch");
        assert!(
            wrote_flag.get(),
            "empty batch triggering lazy GLB sync must mark EngineWriter::wrote()"
        );
        assert!(
            s6.driver_wrote,
            "EngineStepOutput must report driver_wrote when lazy sync mutated scene"
        );
        assert!(
            s6.script_events.iter().any(|e| e.name == "driver_settled"),
            "Scene3D controller initialized during empty driver batch must settle in the same step: {:?}",
            s6.script_events
        );

        // 7. Replacing a GLB asset after retiring the last 3D node must release strong
        //    references to the superseded `BakedScene` without eagerly baking the replacement.
        let mut file7 = EngineFile::new_empty(400.0, 400.0).expect("file7");
        let (mid7, _) = file7
            .register_model3d_validated("replaceable.glb", minimal_test_glb())
            .expect("register v1 replaceable.glb");
        let mut player7 = file7.instantiate(0).expect("player7");
        let mut m7_create = NxcbBuilder::new();
        m7_create.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
        m7_create.create(2, TYPE_MODEL3D, Some(ObjectRef::Id(1)), None);
        m7_create.set_unsigned(ObjectRef::Id(2), PROP_MODEL3D_ASSET_ID, mid7);
        player7
            .apply_command_buffer(&m7_create.finish())
            .expect("mount replaceable model");
        let weak_v1_baked = std::sync::Arc::downgrade(
            &player7
                .scene
                .models
                .registered_asset(mid7)
                .expect("v1 synced into models")
                .baked,
        );
        assert!(weak_v1_baked.upgrade().is_some());

        // Retire the last 3D node so player7 becomes 2D-only again.
        let mut m7_drop = NxcbBuilder::new();
        m7_drop.drop_element(ObjectRef::Id(1));
        player7
            .apply_command_buffer(&m7_drop.finish())
            .expect("drop replaceable model");
        assert!(!player7.scene.has_live_3d_nodes());

        // Replace asset `mid7` with a new unbaked GLB payload and sync player7.
        reset_glb_bake_count();
        let mut glb_v2 = minimal_test_glb();
        glb_v2.extend_from_slice(&[0u8; 4]); // distinct bytes so store drops v1 cached Arc
        file7.register_model3d_with_id(mid7, "replaceable.glb", glb_v2);
        player7.sync_assets();
        assert_eq!(
            glb_bake_count(),
            0,
            "retired 3D scene must not eagerly bake replacement GLB"
        );
        assert!(
            weak_v1_baked.upgrade().is_none(),
            "superseded GLB BakedScene must be evicted from retired 3D scene caches"
        );
        assert!(
            player7.scene.models.registered_asset(mid7).is_none(),
            "superseded model must be removed from Model3dTable"
        );

        // 10. Lazy GLB sync after renaming an explicit ID onto an existing name must bind
        //     the current name owner (`model3d_by_name`) rather than replaying vector order.
        let mut file10 = EngineFile::new_empty(400.0, 400.0).expect("file10");
        let glb_a = minimal_test_glb();
        let mut glb_b = minimal_test_glb();
        glb_b.extend_from_slice(&[0u8; 4]);
        file10
            .register_model3d_validated_with_id(12, "a", &glb_a)
            .expect("register id 12 as a");
        file10
            .register_model3d_validated_with_id(13, "b", &glb_b)
            .expect("register id 13 as b");
        let mut player10 = file10.instantiate(0).expect("player10");
        // Rename ID 12 to "b" while player10 is still 2D-only.
        file10
            .register_model3d_validated_with_id(12, "b", &glb_a)
            .expect("rename id 12 to b");
        let mut mount10 = NxcbBuilder::new();
        mount10.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
        mount10.create(2, TYPE_MODEL3D, Some(ObjectRef::Id(1)), None);
        mount10.set_asset(ObjectRef::Id(2), PROP_MODEL3D_ASSET_ID, "b");
        player10
            .apply_command_buffer(&mount10.finish())
            .expect("mount model named b");
        let model_idx10 = player10
            .scene
            .resolve_ref(ObjectRef::Id(2))
            .expect("model node");
        let model_id10 = crate::id::Model3dId(player10.scene.tree.payload(model_idx10));
        assert_eq!(
            player10
                .scene
                .models
                .model(model_id10)
                .and_then(|m| m.asset_id),
            Some(12),
            "lazy GLB sync must resolve renamed alias 'b' to its current owner (ID 12), not ID 13"
        );
        assert!(
            player10.scene.models.registered_asset(13).is_some(),
            "superseded name holder (ID 13) must remain accessible by numeric ID"
        );

        // 11. Two separate files with different GLBs sharing an explicit ID and both at
        //     models3d_revision == 1 must not collide when synced into the same Scene.
        let mut file11a = EngineFile::new_empty(400.0, 400.0).expect("file11a");
        file11a
            .register_model3d_validated_with_id(50, "shared", &glb_a)
            .expect("file11a register id 50");
        let mut file11b = EngineFile::new_empty(400.0, 400.0).expect("file11b");
        file11b
            .register_model3d_validated_with_id(50, "shared", &glb_b)
            .expect("file11b register id 50");
        let mut standalone = Scene::new();
        file11a.sync_into_scene(&mut standalone);
        let first_ptr = std::sync::Arc::as_ptr(
            &standalone
                .models
                .registered_asset(50)
                .expect("file11a asset")
                .baked,
        );
        file11b.sync_into_scene(&mut standalone);
        let second_ptr = std::sync::Arc::as_ptr(
            &standalone
                .models
                .registered_asset(50)
                .expect("file11b asset")
                .baked,
        );
        assert_ne!(
            first_ptr, second_ptr,
            "syncing a second EngineFile's distinct GLB at the same explicit ID and revision 1 must replace the cached asset"
        );

        // 12. Replaying cached file A ("foo" -> ID 1) after file B ("foo" -> ID 2) into
        //     the same Scene must propagate the alias ownership change to both Model3dTable
        //     and Scene3dTable and advance `scene.revision()`.
        let mut file12a = EngineFile::new_empty(400.0, 400.0).expect("file12a");
        file12a
            .register_model3d_validated_with_id(1, "foo", &glb_a)
            .expect("file12a foo->1");
        let mut file12b = EngineFile::new_empty(400.0, 400.0).expect("file12b");
        file12b
            .register_model3d_validated_with_id(2, "foo", &glb_b)
            .expect("file12b foo->2");
        let mut scene12 = Scene::new();
        file12a.sync_into_scene(&mut scene12);
        assert_eq!(
            scene12
                .scene3d
                .registry
                .borrow()
                .model_names
                .get("foo")
                .copied(),
            Some(1)
        );
        file12b.sync_into_scene(&mut scene12);
        assert_eq!(
            scene12
                .scene3d
                .registry
                .borrow()
                .model_names
                .get("foo")
                .copied(),
            Some(2)
        );
        let rev_before_replay = scene12.revision();
        file12a.sync_into_scene(&mut scene12);
        assert_eq!(
            scene12
                .scene3d
                .registry
                .borrow()
                .model_names
                .get("foo")
                .copied(),
            Some(1),
            "replaying cached GLB alias change must update Scene3dTable model_names"
        );
        assert!(
            scene12.revision() > rev_before_replay,
            "replaying cached GLB alias change must bump scene.revision()"
        );

        // 13. Calling `Scene::register_baked_model3d_asset_revision` twice with the same
        //     ID, baked Arc, and revision but a new name ("a" -> "b") must update
        //     `RegisteredModel3dAsset.name` and propagate `"b"` (removing `"a"`) to
        //     `Scene3dTable` so `scene:model("b")` initializes cleanly.
        let baked13 = Model3dTable::bake_glb(&glb_a).expect("bake13");
        let mut scene13 = Scene::new();
        scene13.register_baked_model3d_asset_revision(17, "a", std::sync::Arc::clone(&baked13), 1);
        assert_eq!(
            scene13
                .scene3d
                .registry
                .borrow()
                .model_names
                .get("a")
                .copied(),
            Some(17)
        );
        let rev13_before = scene13.revision();
        scene13.register_baked_model3d_asset_revision(17, "b", std::sync::Arc::clone(&baked13), 1);
        assert!(scene13.revision() > rev13_before);
        assert_eq!(
            scene13.models.registered_asset(17).map(|a| a.name.as_str()),
            Some("b")
        );
        {
            let reg = scene13.scene3d.registry.borrow();
            assert_eq!(reg.model_names.get("a"), None);
            assert_eq!(reg.model_names.get("b").copied(), Some(17));
        }
        let mut s3d_bc = vec![0u8];
        s3d_bc.extend_from_slice(&compile_luau(
            r#"
return function(scene)
    return {
        init = function(self)
            local m = scene:model("b")
            scene:spawn(m)
        end,
    }
end
"#,
        ));
        scene13.register_script_bytecode(401, "s3d_rename_b.luau", s3d_bc);
        scene13
            .apply_command_buffer(&build_scene3d_box_batch(401, false))
            .expect("mount scene3d b");
        scene13.advance(0.016);
        let s3d_node13 = scene13
            .resolve_ref(ObjectRef::Id(3))
            .expect("scene3d node13");
        let s3d_id13 = Scene3dId(scene13.tree.payload(s3d_node13));
        let entry13 = scene13.scene3d.entry(s3d_id13).expect("entry13");
        assert!(
            entry13.initialized && entry13.last_error.is_none(),
            "scene:model(\"b\") must initialize after same-revision cached rename: {:?}",
            entry13.last_error
        );

        // 14. Renaming an explicit ID (17: "old" -> "new") after retiring the last
        //     `<model3d>` must leave a remounted `<model3d>` bound to "old" identically
        //     unresolved whether `sync_assets()` ran before remounting or not.
        for sync_before_remount in [false, true] {
            let mut file14 = EngineFile::new_empty(400.0, 400.0).expect("file14");
            file14
                .register_model3d_validated_with_id(17, "old", &glb_a)
                .expect("register 17 old");
            let mut player14 = file14.instantiate(0).expect("player14");
            let mut b1 = NxcbBuilder::new();
            b1.create(9, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b1.create(10, TYPE_MODEL3D, Some(ObjectRef::Id(9)), None);
            b1.set_asset(ObjectRef::Id(10), PROP_MODEL3D_ASSET_ID, "old");
            player14
                .apply_command_buffer(&b1.finish())
                .expect("mount old");
            assert_eq!(
                player14
                    .scene
                    .models
                    .registered_asset(17)
                    .map(|a| a.name.as_str()),
                Some("old")
            );
            let old_handle = player14
                .scene
                .resolve_ref(ObjectRef::Id(10))
                .expect("old model node");
            let old_mid = crate::id::Model3dId(player14.scene.tree.payload(old_handle));
            assert_eq!(
                player14.scene.models.model(old_mid).and_then(|e| e.asset_id),
                Some(17)
            );

            // Retire the last `<model3d>` node, then rename ID 17 from "old" to "new".
            let mut b_del = NxcbBuilder::new();
            b_del.drop_element(ObjectRef::Id(9));
            player14
                .apply_command_buffer(&b_del.finish())
                .expect("delete old");
            assert!(!player14.scene.has_live_3d_nodes());

            file14
                .register_model3d_validated_with_id(17, "new", &glb_b)
                .expect("rename 17 old->new");
            if sync_before_remount {
                player14.sync_assets();
            }

            // Remount a `<model3d>` bound to obsolete alias "old" and one bound to "new".
            let mut b2 = NxcbBuilder::new();
            b2.create(19, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b2.create(20, TYPE_MODEL3D, Some(ObjectRef::Id(19)), None);
            b2.set_asset(ObjectRef::Id(20), PROP_MODEL3D_ASSET_ID, "old");
            b2.create(21, TYPE_MODEL3D, Some(ObjectRef::Id(19)), None);
            b2.set_asset(ObjectRef::Id(21), PROP_MODEL3D_ASSET_ID, "new");
            player14
                .apply_command_buffer(&b2.finish())
                .expect("remount old and new");

            let remount_old_node = player14
                .scene
                .resolve_ref(ObjectRef::Id(20))
                .expect("remount old node");
            let remount_old_mid =
                crate::id::Model3dId(player14.scene.tree.payload(remount_old_node));
            assert_eq!(
                player14
                    .scene
                    .models
                    .model(remount_old_mid)
                    .and_then(|e| e.asset_id),
                None,
                "obsolete alias \"old\" must remain unresolved regardless of sync_before_remount={sync_before_remount}"
            );
            let remount_new_node = player14
                .scene
                .resolve_ref(ObjectRef::Id(21))
                .expect("remount new node");
            let remount_new_mid =
                crate::id::Model3dId(player14.scene.tree.payload(remount_new_node));
            assert_eq!(
                player14
                    .scene
                    .models
                    .model(remount_new_mid)
                    .and_then(|e| e.asset_id),
                Some(17),
                "new alias \"new\" must resolve to ID 17 (sync_before_remount={sync_before_remount})"
            );
        }

        // 15. Replacing a cached GLB with invalid bytes must evict the superseded
        //     asset identically on retire+remount whether `sync_assets()` ran before
        //     remounting or not.
        for sync_before_remount in [false, true] {
            let mut file15 = EngineFile::new_empty(400.0, 400.0).expect("file15");
            file15
                .register_model3d_validated_with_id(27, "fragile", &glb_a)
                .expect("register 27 fragile");
            let mut player15 = file15.instantiate(0).expect("player15");
            let mut b1 = NxcbBuilder::new();
            b1.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b1.create(2, TYPE_MODEL3D, Some(ObjectRef::Id(1)), None);
            b1.set_asset(ObjectRef::Id(2), PROP_MODEL3D_ASSET_ID, "fragile");
            player15
                .apply_command_buffer(&b1.finish())
                .expect("mount fragile");
            assert!(player15.scene.models.registered_asset(27).is_some());

            let mut b_del = NxcbBuilder::new();
            b_del.drop_element(ObjectRef::Id(1));
            player15
                .apply_command_buffer(&b_del.finish())
                .expect("retire fragile");
            assert!(!player15.scene.has_live_3d_nodes());

            // Overwrite ID 27 with invalid GLB bytes via unchecked `register_model3d_with_id`.
            file15.register_model3d_with_id(27, "fragile", b"not-a-glb".to_vec());
            if sync_before_remount {
                player15.sync_assets();
            }

            let mut b2 = NxcbBuilder::new();
            b2.create(3, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            b2.create(4, TYPE_MODEL3D, Some(ObjectRef::Id(3)), None);
            b2.set_asset(ObjectRef::Id(4), PROP_MODEL3D_ASSET_ID, "fragile");
            player15
                .apply_command_buffer(&b2.finish())
                .expect("remount fragile");
            assert!(
                player15.scene.models.registered_asset(27).is_none(),
                "failed GLB replacement must evict superseded asset regardless of sync_before_remount={sync_before_remount}"
            );
            let remount_node = player15
                .scene
                .resolve_ref(ObjectRef::Id(4))
                .expect("remount fragile node");
            let remount_mid = crate::id::Model3dId(player15.scene.tree.payload(remount_node));
            assert_eq!(
                player15
                    .scene
                    .models
                    .model(remount_mid)
                    .and_then(|e| e.asset_id),
                None,
                "failed GLB replacement must clear name-bound model ID regardless of sync_before_remount={sync_before_remount}"
            );
        }

        // 16. Raw `Scene::register_model3d_asset_revision` must detect alias ownership
        //     changes on same-revision cache hits (ID 1 "foo" -> ID 2 "foo" -> replay
        //     ID 1 "foo" rev 1), updating both `Scene3dTable.model_names` and `scene.revision()`.
        let mut scene16 = Scene::new();
        scene16
            .register_model3d_asset_revision(1, "foo", &glb_a, 1)
            .expect("raw 1 foo");
        scene16
            .register_model3d_asset_revision(2, "foo", &glb_b, 1)
            .expect("raw 2 foo");
        assert_eq!(
            scene16
                .scene3d
                .registry
                .borrow()
                .model_names
                .get("foo")
                .copied(),
            Some(2)
        );
        let rev16_before = scene16.revision();
        scene16
            .register_model3d_asset_revision(1, "foo", &glb_a, 1)
            .expect("raw replay 1 foo");
        assert_eq!(
            scene16
                .scene3d
                .registry
                .borrow()
                .model_names
                .get("foo")
                .copied(),
            Some(1),
            "raw GLB same-revision replay must update Scene3dTable model_names"
        );
        assert!(
            scene16.revision() > rev16_before,
            "raw GLB same-revision alias replay must bump scene.revision()"
        );

        // 17. Evicting a failed GLB replacement on a live initialized Scene3D world
        //     must mark `dirty_render`, `dirty_transforms`, and affected entity bounds
        //     dirty so stale cached offscreen pixels and bounds are never reused.
        let mut file17 = EngineFile::new_empty(400.0, 400.0).expect("file17");
        let (mid17, _) = file17
            .register_model3d_validated("live_evict.glb", &glb_a)
            .expect("register live_evict.glb");
        let (sid17, _) = file17.register_script("live_evict_s3d.luau", {
            let mut env = vec![0u8];
            env.extend_from_slice(&compile_luau(
                r#"
                return function(scene)
                    return {
                        init = function(self)
                            local m = scene:model("live_evict.glb")
                            scene:spawn(m)
                        end,
                    }
                end
                "#,
            ));
            env
        });
        let mut player17 = file17.instantiate(0).expect("player17");
        player17
            .apply_command_buffer(&build_scene3d_box_batch(sid17, false))
            .expect("mount live scene3d");
        let _ = player17.step(&EngineStepInput::default()).expect("init step");
        let s3d_node17 = player17
            .scene
            .resolve_ref(ObjectRef::Id(3))
            .expect("scene3d node17");
        let s3d_id17 = Scene3dId(player17.scene.tree.payload(s3d_node17));
        {
            let entry = player17.scene.scene3d.entry(s3d_id17).expect("entry17");
            let mut w = entry.world.borrow_mut();
            w.dirty_render = false;
            w.dirty_transforms = false;
            for idx in 0..w.alive.len() {
                if w.alive[idx] {
                    w.dirty_world[idx] = false;
                    w.anim_bounds_dirty[idx] = false;
                }
            }
        }
        // Overwrite `mid17` with invalid bytes and sync the live player.
        file17.register_model3d_with_id(mid17, "live_evict.glb", b"corrupt-glb".to_vec());
        player17.sync_assets();
        {
            let entry = player17.scene.scene3d.entry(s3d_id17).expect("entry17");
            let w = entry.world.borrow();
            assert!(
                w.dirty_render && w.dirty_transforms,
                "evicting a failed GLB replacement must invalidate live Scene3D render & transform dirty flags"
            );
            let mut checked_entity = false;
            for idx in 0..w.alive.len() {
                if w.alive[idx]
                    && matches!(w.source[idx], EntityGeometrySource::Model { asset_id, .. } if asset_id == mid17)
                {
                    assert!(
                        w.dirty_world[idx] && w.anim_bounds_dirty[idx],
                        "evicting a failed GLB replacement must invalidate spawned entity bounds"
                    );
                    checked_entity = true;
                }
            }
            assert!(checked_entity, "expected spawned model entity in world17");
        }
    }

    #[cfg(feature = "scripting-luau")]
    #[test]
    fn luau_scene3d_haptics_lifecycle_and_fault_isolation() {
        use crate::haptic::EngineHapticCommandKind;
        use crate::player::{
            EngineDriver, EngineDriverRound, EngineFile, EngineStepInput, EngineWriter,
        };
        use crate::scene::TYPE_LAYOUT_COMPONENT;

        // Lifecycle boundaries: set_sleep, CommandRecord::Sleep, script reload, asset swap, retire, and driver fault!
        let long_s3d = r#"
            return function(scene)
                return {
                    init = function(self)
                        scene:haptic({ at = 0, duration = 2000, intensity = 0.8 })
                    end,
                }
            end
        "#;
        let silent_s3d = r#"
            return function(scene)
                return { init = function(self) end }
            end
        "#;
        let mut file = EngineFile::new_empty(200.0, 200.0).expect("empty file");
        let (sid_long, _) = file.register_script("long.luau", {
            let mut env = vec![0u8];
            env.extend_from_slice(&compile_luau(long_s3d));
            env
        });
        let (sid_silent, _) = file.register_script("silent.luau", {
            let mut env = vec![0u8];
            env.extend_from_slice(&compile_luau(silent_s3d));
            env
        });
        let mut player = file.instantiate(0).expect("player");
        let mut mount = NxcbBuilder::new();
        mount
            .create(10, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(11, TYPE_SCENE3D, Some(ObjectRef::Id(10)), None)
            .set_unsigned(ObjectRef::Id(11), PROP_SCENE3D_SCRIPT_ASSET_ID, sid_long);
        player
            .apply_command_buffer(&mount.finish())
            .expect("mount");
        let out0 = player.step(&EngineStepInput::default()).expect("step 0");
        assert_eq!(out0.haptic_commands.len(), 1);
        let owner_s3d = match &out0.haptic_commands[0].kind {
            EngineHapticCommandKind::Pulses { owner_id, .. } => *owner_id,
            other => panic!("expected Pulses, got {other:?}"),
        };

        // Asset swap (PROP_SCENE3D_SCRIPT_ASSET_ID -> silent) emits Stop!
        let mut swap = NxcbBuilder::new();
        swap.set_unsigned(ObjectRef::Id(11), PROP_SCENE3D_SCRIPT_ASSET_ID, sid_silent);
        player.apply_command_buffer(&swap.finish()).expect("swap");
        let out1 = player
            .step(&EngineStepInput {
                dt: 0.016,
                ..EngineStepInput::default()
            })
            .expect("step 1");
        assert_eq!(
            out1.haptic_commands,
            vec![crate::haptic::EngineHapticCommand {
                offset_ms: 0.0,
                kind: EngineHapticCommandKind::Stop {
                    owner_id: owner_s3d
                },
            }]
        );

        // Swap back to long, publish, then test CommandRecord::Sleep!
        let mut swap_back = NxcbBuilder::new();
        swap_back.set_unsigned(ObjectRef::Id(11), PROP_SCENE3D_SCRIPT_ASSET_ID, sid_long);
        player
            .apply_command_buffer(&swap_back.finish())
            .expect("swap back");
        let out2 = player
            .step(&EngineStepInput {
                dt: 0.016,
                ..EngineStepInput::default()
            })
            .expect("step 2");
        assert_eq!(out2.haptic_commands.len(), 1);

        let mut sleep_b = NxcbBuilder::new();
        sleep_b.sleep(true, &[ObjectRef::Id(10)]);
        player
            .apply_command_buffer(&sleep_b.finish())
            .expect("sleep");
        let out3 = player
            .step(&EngineStepInput {
                dt: 0.016,
                ..EngineStepInput::default()
            })
            .expect("step 3");
        assert_eq!(
            out3.haptic_commands,
            vec![crate::haptic::EngineHapticCommand {
                offset_ms: 0.0,
                kind: EngineHapticCommandKind::Stop {
                    owner_id: owner_s3d
                },
            }]
        );

        // Wake, verify reload-while-active emits Stop + new Pulses, verify direct set_sleep,
        // and verify driver fault discards unpublished plays while preserving teardown Stop!
        let mut wake_b = NxcbBuilder::new();
        wake_b.sleep(false, &[ObjectRef::Id(10)]);
        player.apply_command_buffer(&wake_b.finish()).expect("wake");
        // Reload script bytecode to start a fresh 2000ms pattern:
        player.scene.register_script_bytecode(
            sid_long,
            "long.luau",
            compile_luau(
                r#"
                return function(scene)
                    return {
                        init = function(self)
                            scene:haptic({ at = 0, duration = 2000, intensity = 0.7 })
                        end,
                    }
                end
                "#,
            ),
        );
        let out4 = player
            .step(&EngineStepInput {
                dt: 0.016,
                ..EngineStepInput::default()
            })
            .expect("step 4");
        assert_eq!(out4.haptic_commands.len(), 1);

        // Reload while active -> emits Stop for prior play AND new Pulses!
        player.scene.register_script_bytecode(
            sid_long,
            "long.luau",
            compile_luau(
                r#"
                return function(scene)
                    return {
                        init = function(self)
                            scene:haptic({ at = 0, duration = 2000, intensity = 0.6 })
                        end,
                    }
                end
                "#,
            ),
        );
        let out4b = player
            .step(&EngineStepInput {
                dt: 0.016,
                ..EngineStepInput::default()
            })
            .expect("step 4b reload while active");
        assert_eq!(out4b.haptic_commands.len(), 2, "{:?}", out4b.haptic_commands);
        assert_eq!(
            out4b.haptic_commands[0].kind,
            EngineHapticCommandKind::Stop {
                owner_id: owner_s3d
            }
        );
        assert!(matches!(
            out4b.haptic_commands[1].kind,
            EngineHapticCommandKind::Pulses { owner_id, .. } if owner_id == owner_s3d
        ));

        // Direct Scene::set_sleep(true) stops active haptic immediately on next step!
        assert!(player.scene.set_sleep(ObjectRef::Id(10), true));
        let out4c = player
            .step(&EngineStepInput {
                dt: 0.016,
                ..EngineStepInput::default()
            })
            .expect("step 4c set_sleep");
        assert_eq!(
            out4c.haptic_commands,
            vec![crate::haptic::EngineHapticCommand {
                offset_ms: 0.0,
                kind: EngineHapticCommandKind::Stop {
                    owner_id: owner_s3d
                },
            }]
        );
        assert!(player.scene.set_sleep(ObjectRef::Id(10), false));
        // Reload once more so owner_s3d is active again before driver fault test:
        player.scene.register_script_bytecode(
            sid_long,
            "long.luau",
            compile_luau(
                r#"
                return function(scene)
                    return {
                        init = function(self)
                            scene:haptic({ at = 0, duration = 2000, intensity = 0.65 })
                        end,
                    }
                end
                "#,
            ),
        );
        let out4d = player
            .step(&EngineStepInput {
                dt: 0.016,
                ..EngineStepInput::default()
            })
            .expect("step 4d reactivate");
        assert_eq!(out4d.haptic_commands.len(), 1);

        struct FaultingDriver {
            nxcb: Vec<u8>,
            ran: bool,
        }
        impl EngineDriver for FaultingDriver {
            fn drive(
                &mut self,
                _round: EngineDriverRound<'_>,
                writer: &mut EngineWriter<'_>,
            ) -> Result<(), String> {
                if !self.ran {
                    self.ran = true;
                    writer
                        .apply_command_buffer(&self.nxcb)
                        .map_err(|e| format!("{e:?}"))?;
                    return Err("simulated driver fault".to_owned());
                }
                Ok(())
            }
        }
        // In the faulting round: drop active node 10 AND create a brand-new node 20 that plays a haptic!
        let mut fault_b = NxcbBuilder::new();
        fault_b
            .drop_element(ObjectRef::Id(10))
            .create(20, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(21, TYPE_SCENE3D, Some(ObjectRef::Id(20)), None)
            .set_unsigned(ObjectRef::Id(21), PROP_SCENE3D_SCRIPT_ASSET_ID, sid_long);
        player.set_driver(Some(Box::new(FaultingDriver {
            nxcb: fault_b.finish(),
            ran: false,
        })));
        let fault_res = player.step(&EngineStepInput {
            dt: 0.016,
            ..EngineStepInput::default()
        });
        assert!(fault_res.is_err(), "expected driver fault");
        // Next step commits: the dropped node's Stop is preserved; node 21 was created in the
        // faulted driver round before step_settle ran, so it instantiates cleanly on this next step
        // (while any unpublished plays queued BEFORE the fault were discarded!).
        let after_fault = player
            .step(&EngineStepInput {
                dt: 0.016,
                ..EngineStepInput::default()
            })
            .expect("step after fault");
        assert!(
            after_fault.haptic_commands.iter().any(|c| {
                c.kind
                    == EngineHapticCommandKind::Stop {
                        owner_id: owner_s3d,
                    }
            }),
            "teardown Stop for dropped active owner must survive driver fault: {:?}",
            after_fault.haptic_commands
        );
    }

    /// Builds a rigged + multi-clip + named-morph-target GLB fixture for mascot engine tests:
    /// - Node 0: skinned + morphed triangle (`Blink`, `Smile`)
    /// - Node 1: `Root` joint at `(0, 1, 0)`, child `[2]`
    /// - Node 2: `Head` joint at `(0, 2, 0)` (model-space rest `(0, 3, 0)`)
    /// - Clips (duration 1.0s each):
    ///   - 0 `"Idle"`: Head T=(0,2,0), R=IDENTITY, S=(1,1,1), morphs=[0.0, 0.2]
    ///   - 1 `"Wave"`: Head T=(0,4,0), R=-quat(Y,+90deg) (negated!), S=(3,3,3), morphs=[0.8, 1.0]
    ///   - 2 `"Jump"`: Head T=(2,6,0), R=quat(X,+90deg), S=(1,5,1), morphs=[0.4, 0.0]
    fn build_rigged_morphed_mascot_glb() -> Vec<u8> {
        use std::f32::consts::FRAC_PI_2;

        let mut bin = Vec::new();
        let mut bvs = Vec::new();
        let mut accs = Vec::new();
        fn push_f32s(
            bin: &mut Vec<u8>,
            bvs: &mut Vec<String>,
            accs: &mut Vec<String>,
            vals: &[f32],
            acc_type: &str,
            count: usize,
        ) -> usize {
            while bin.len() % 4 != 0 {
                bin.push(0);
            }
            let off = bin.len();
            for &v in vals {
                bin.extend_from_slice(&v.to_le_bytes());
            }
            let len = bin.len() - off;
            let bv_idx = bvs.len();
            bvs.push(format!(
                r#"{{"buffer":0,"byteOffset":{off},"byteLength":{len}}}"#
            ));
            let acc_idx = accs.len();
            accs.push(format!(
                r#"{{"bufferView":{bv_idx},"componentType":5126,"count":{count},"type":"{acc_type}"}}"#
            ));
            acc_idx
        }

        // 0: POSITION (3 verts)
        let pos_acc = push_f32s(
            &mut bin,
            &mut bvs,
            &mut accs,
            &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            "VEC3",
            3,
        );
        // 1: JOINTS_0 (u8x4 * 3 -> joint 1 = Head)
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let j_off = bin.len();
        bin.extend_from_slice(&[1u8, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0]);
        let j_bv = bvs.len();
        bvs.push(format!(
            r#"{{"buffer":0,"byteOffset":{j_off},"byteLength":12}}"#
        ));
        let joints_acc = accs.len();
        accs.push(format!(
            r#"{{"bufferView":{j_bv},"componentType":5121,"count":3,"type":"VEC4"}}"#
        ));
        // 2: WEIGHTS_0
        let weights_acc = push_f32s(
            &mut bin,
            &mut bvs,
            &mut accs,
            &[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
            "VEC4",
            3,
        );
        // 3: inverseBindMatrices (2 identity MAT4s)
        let mut ibms = Vec::with_capacity(32);
        ibms.extend_from_slice(&model_math::IDENTITY);
        ibms.extend_from_slice(&model_math::IDENTITY);
        let ibm_acc = push_f32s(&mut bin, &mut bvs, &mut accs, &ibms, "MAT4", 2);
        // 4, 5: morph target position deltas ("Blink", "Smile")
        let morph0_acc = push_f32s(
            &mut bin,
            &mut bvs,
            &mut accs,
            &[0.0, 0.1, 0.0, 0.0, 0.1, 0.0, 0.0, 0.1, 0.0],
            "VEC3",
            3,
        );
        let morph1_acc = push_f32s(
            &mut bin,
            &mut bvs,
            &mut accs,
            &[0.0, 0.2, 0.0, 0.0, 0.2, 0.0, 0.0, 0.2, 0.0],
            "VEC3",
            3,
        );

        // Shared 2-keyframe time accessor [0.0, 1.0]
        let time_acc = push_f32s(&mut bin, &mut bvs, &mut accs, &[0.0, 1.0], "SCALAR", 2);

        let q_id = quat::IDENTITY;
        let q_y90 = quat::from_axis_angle([0.0, 1.0, 0.0], FRAC_PI_2);
        // Explicitly negated quaternion for Wave to test shortest-path slerp!
        let q_y90_neg = [-q_y90[0], -q_y90[1], -q_y90[2], -q_y90[3]];
        let q_x90 = quat::from_axis_angle([1.0, 0.0, 0.0], FRAC_PI_2);

        let mut make_clip = |name: &str,
                             t: [f32; 3],
                             r: [f32; 4],
                             s: [f32; 3],
                             w: [f32; 2]|
         -> String {
            let t_acc = push_f32s(
                &mut bin,
                &mut bvs,
                &mut accs,
                &[t[0], t[1], t[2], t[0], t[1], t[2]],
                "VEC3",
                2,
            );
            let r_acc = push_f32s(
                &mut bin,
                &mut bvs,
                &mut accs,
                &[r[0], r[1], r[2], r[3], r[0], r[1], r[2], r[3]],
                "VEC4",
                2,
            );
            let s_acc = push_f32s(
                &mut bin,
                &mut bvs,
                &mut accs,
                &[s[0], s[1], s[2], s[0], s[1], s[2]],
                "VEC3",
                2,
            );
            let w_acc = push_f32s(
                &mut bin,
                &mut bvs,
                &mut accs,
                &[w[0], w[1], w[0], w[1]],
                "SCALAR",
                4,
            );
            format!(
                r#"{{"name":"{name}","samplers":[{{"input":{time_acc},"output":{t_acc},"interpolation":"LINEAR"}},{{"input":{time_acc},"output":{r_acc},"interpolation":"LINEAR"}},{{"input":{time_acc},"output":{s_acc},"interpolation":"LINEAR"}},{{"input":{time_acc},"output":{w_acc},"interpolation":"LINEAR"}}],"channels":[{{"sampler":0,"target":{{"node":2,"path":"translation"}}}},{{"sampler":1,"target":{{"node":2,"path":"rotation"}}}},{{"sampler":2,"target":{{"node":2,"path":"scale"}}}},{{"sampler":3,"target":{{"node":0,"path":"weights"}}}}]}}"#
            )
        };
        let clip_idle = make_clip("Idle", [0.0, 2.0, 0.0], q_id, [1.0, 1.0, 1.0], [0.0, 0.2]);
        let clip_wave = make_clip(
            "Wave",
            [0.0, 4.0, 0.0],
            q_y90_neg,
            [3.0, 3.0, 3.0],
            [0.8, 1.0],
        );
        let clip_jump = make_clip("Jump", [2.0, 6.0, 0.0], q_x90, [1.0, 5.0, 1.0], [0.4, 0.0]);

        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let json_str = format!(
            r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{}],"accessors":[{}],"meshes":[{{"extras":{{"targetNames":["Blink","Smile"]}},"weights":[0.0,0.0],"primitives":[{{"attributes":{{"POSITION":{pos_acc},"JOINTS_0":{joints_acc},"WEIGHTS_0":{weights_acc}}},"targets":[{{"POSITION":{morph0_acc}}},{{"POSITION":{morph1_acc}}}]}}]}}],"skins":[{{"joints":[1,2],"inverseBindMatrices":{ibm_acc}}}],"nodes":[{{"name":"BodyMesh","mesh":0,"skin":0}},{{"name":"Root","translation":[0,1,0],"children":[2]}},{{"name":"Head","translation":[0,2,0]}}],"animations":[{clip_idle},{clip_wave},{clip_jump}],"scenes":[{{"nodes":[0,1]}}],"scene":0}}"#,
            bin.len(),
            bvs.join(","),
            accs.join(","),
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
        glb
    }

    #[test]
    fn mascot_crossfade_additive_bones_bone_sockets_and_morph_clear_rust_unit() {
        use std::f32::consts::{FRAC_PI_2, FRAC_PI_4};
        use crate::scene::Scene;

        let glb = build_rigged_morphed_mascot_glb();
        let mut scene = Scene::with_size(320.0, 320.0);
        scene
            .register_model3d_asset(7, "mascot.glb", &glb)
            .expect("register mascot glb");
        let reg = Rc::clone(&scene.scene3d.registry);
        let mut w = Scene3dWorld::new(NodeIdx::ROOT, Rc::clone(&reg), Rc::new(Cell::new(1)));
        let e = w
            .spawn_entity(EntityGeometrySource::Model {
                asset_id: 7,
                normalize: false,
            })
            .expect("spawn mascot");
        let slot = e.slot as usize;

        // 1. Crossfade Idle -> Wave over 0.4s: midpoint (0.2s) blends T, shortest-path R, S, morphs.
        w.crossfade_clip(e, ClipSelector::Name("Idle"), 0.0, CrossfadeClipOptions::default());
        assert!(w.anim_state[slot].as_ref().unwrap().crossfade.is_none());
        assert_eq!(w.anim_state[slot].as_ref().unwrap().clip_index, Some(0));

        w.crossfade_clip(e, ClipSelector::Index(1), 0.4, CrossfadeClipOptions::default());
        assert!(w.has_playing_clips());
        assert!(w.advance_clips(0.2));
        {
            let r = reg.borrow();
            let model = &r.models_by_id.get(&7).unwrap().model;
            let anim = w.anim_state[slot].as_ref().unwrap();
            assert!(anim.crossfade.is_some());
            let sampled = evaluate_entity_clip_pose(model, anim);
            let head = sampled.parts[2].expect("head TRS");
            assert!((head.translation[1] - 3.0).abs() < 1e-4, "{:?}", head.translation);
            assert!((head.scale[0] - 2.0).abs() < 1e-4, "{:?}", head.scale);
            // Shortest-path slerp midpoint between IDENTITY and -quat(Y, +90deg) is +45deg Y.
            let expected_rot = quat::to_matrix(quat::from_axis_angle([0.0, 1.0, 0.0], FRAC_PI_4));
            let actual_rot = quat::to_matrix(head.rotation);
            for k in 0..16 {
                assert!(
                    (actual_rot[k] - expected_rot[k]).abs() < 1e-4,
                    "crossfade midpoint rotation mismatch at {k}: {actual_rot:?} vs {expected_rot:?}"
                );
            }
            assert!((sampled.weights[0][0] - 0.4).abs() < 1e-4);
            assert!((sampled.weights[0][1] - 0.6).abs() < 1e-4);
        }

        // 2. Interrupt crossfade mid-flight into "Jump" over 0.4s -> ZERO snap at elapsed=0!
        let pre_interrupt_pose = {
            let r = reg.borrow();
            let model = &r.models_by_id.get(&7).unwrap().model;
            evaluate_entity_clip_pose(model, w.anim_state[slot].as_ref().unwrap())
        };
        w.crossfade_clip(e, ClipSelector::Name("Jump"), 0.4, CrossfadeClipOptions::default());
        {
            let r = reg.borrow();
            let model = &r.models_by_id.get(&7).unwrap().model;
            let at_zero = evaluate_entity_clip_pose(model, w.anim_state[slot].as_ref().unwrap());
            let p0 = pre_interrupt_pose.parts[2].unwrap();
            let p1 = at_zero.parts[2].unwrap();
            for c in 0..3 {
                assert!((p0.translation[c] - p1.translation[c]).abs() < 1e-5);
                assert!((p0.scale[c] - p1.scale[c]).abs() < 1e-5);
            }
            assert!((at_zero.weights[0][0] - pre_interrupt_pose.weights[0][0]).abs() < 1e-5);
            assert!((at_zero.weights[0][1] - pre_interrupt_pose.weights[0][1]).abs() < 1e-5);
        }
        // Midpoint of Snapshot -> Jump (0.2s): T=(1.0, 4.5, 0), S=(1.5, 3.5, 1.0), weights=[0.4, 0.3].
        assert!(w.advance_clips(0.2));
        {
            let r = reg.borrow();
            let model = &r.models_by_id.get(&7).unwrap().model;
            let mid2 = evaluate_entity_clip_pose(model, w.anim_state[slot].as_ref().unwrap());
            let head = mid2.parts[2].unwrap();
            assert!((head.translation[0] - 1.0).abs() < 1e-4);
            assert!((head.translation[1] - 4.5).abs() < 1e-4);
            assert!((head.scale[0] - 1.5).abs() < 1e-4);
            assert!((head.scale[1] - 3.5).abs() < 1e-4);
            assert!(head.rotation.iter().all(|v| v.is_finite()));
            assert!((mid2.weights[0][0] - 0.4).abs() < 1e-4);
            assert!((mid2.weights[0][1] - 0.3).abs() < 1e-4);
        }
        // Complete crossfade -> crossfade drops cleanly (`None`), hands off to "Jump",
        // and snapshot bytes drop back to 0.
        assert!(w.total_crossfade_snapshot_bytes > 0);
        assert!(w.advance_clips(0.25));
        assert!(w.anim_state[slot].as_ref().unwrap().crossfade.is_none());
        assert_eq!(w.total_crossfade_snapshot_bytes, 0);
        assert_eq!(w.anim_state[slot].as_ref().unwrap().clip_index, Some(2));

        // Exhausted snapshot budget falls back deterministically to CrossfadeFrom::Clip without allocating.
        w.crossfade_clip(e, ClipSelector::Name("Idle"), 0.0, CrossfadeClipOptions::default());
        w.crossfade_clip(e, ClipSelector::Name("Wave"), 0.4, CrossfadeClipOptions::default());
        assert!(w.advance_clips(0.2));
        w.total_crossfade_snapshot_bytes = MAX_SCENE3D_CROSSFADE_SNAPSHOT_BYTES;
        w.crossfade_clip(e, ClipSelector::Name("Jump"), 0.4, CrossfadeClipOptions::default());
        assert!(
            matches!(
                w.anim_state[slot].as_ref().unwrap().crossfade.as_ref().unwrap().from,
                CrossfadeFrom::Clip { .. }
            ),
            "interrupted crossfade past snapshot byte budget must fall back to Clip without retaining Snapshot"
        );
        assert_eq!(w.total_crossfade_snapshot_bytes, MAX_SCENE3D_CROSSFADE_SNAPSHOT_BYTES);
        w.total_crossfade_snapshot_bytes = 0;

        // Non-positive / NaN duration switches immediately with no crossfade.
        w.crossfade_clip(e, ClipSelector::Name("Wave"), f32::NAN, CrossfadeClipOptions::default());
        assert!(w.anim_state[slot].as_ref().unwrap().crossfade.is_none());
        assert_eq!(w.anim_state[slot].as_ref().unwrap().clip_index, Some(1));

        // 3. Additive bone overrides + Bone world transform getters (with parent + entity transforms).
        let parent = w.spawn_entity(EntityGeometrySource::Empty).expect("parent");
        w.local_pos[parent.slot as usize] = [10.0, 0.0, 0.0];
        w.local_rot[parent.slot as usize] = quat::from_axis_angle([0.0, 1.0, 0.0], FRAC_PI_2);
        w.dirty_world[parent.slot as usize] = true;
        w.set_entity_parent(e, Some(parent)).expect("set parent");
        w.local_pos[slot] = [0.0, 0.0, 2.0];
        w.local_scale[slot] = [2.0, 2.0, 2.0];
        w.dirty_world[slot] = true;
        w.dirty_transforms = true;

        // Wave places Head at model-space (0, 1 + 4, 0) = (0, 5, 0) with R_y(+90deg).
        // Entity local scale 2 -> (0, 10, 0), + local pos (0, 0, 2) -> (0, 10, 2).
        // Parent rotates +90deg around Y: (x,y,z)->(z,y,-x) => (2, 10, 0) + (10, 0, 0) = (12, 10, 0)!
        // Total rotation = parent R_y(90) * Head R_y(90) = R_y(180deg).
        let delta_pitch = quat::from_axis_angle([1.0, 0.0, 0.0], FRAC_PI_2);
        w.set_bone_override(
            e,
            BoneQuery::Name("Head"),
            delta_pitch,
            nux_model3d::BoneOverrideMode::Additive,
            0.5,
        );
        let (bpos, brot) = w
            .bone_world_transform(e, BoneQuery::Name("Head"))
            .expect("bone world transform");
        assert!((bpos[0] - 12.0).abs() < 1e-4, "{bpos:?}");
        assert!((bpos[1] - 10.0).abs() < 1e-4, "{bpos:?}");
        assert!((bpos[2] - 0.0).abs() < 1e-4, "{bpos:?}");
        let expected_wrot = quat::mul(
            quat::from_axis_angle([0.0, 1.0, 0.0], std::f32::consts::PI),
            quat::from_axis_angle([1.0, 0.0, 0.0], FRAC_PI_4),
        );
        let wm_actual = quat::to_matrix(brot);
        let wm_expected = quat::to_matrix(expected_wrot);
        for k in 0..16 {
            assert!(
                (wm_actual[k] - wm_expected[k]).abs() < 1e-4,
                "boneWorldRotation mismatch at {k}: {wm_actual:?} vs {wm_expected:?}"
            );
        }
        // Indexed bone lookup (1 -> Head) matches named lookup identically.
        let (bpos_idx, brot_idx) = w
            .bone_world_transform(e, BoneQuery::Index(1))
            .expect("indexed bone world transform");
        assert_eq!(bpos_idx, bpos);
        assert_eq!(brot_idx, brot);
        // Missing bone or non-model entity returns None.
        assert!(w.bone_world_transform(e, BoneQuery::Name("Nope")).is_none());
        assert!(w.bone_world_transform(e, BoneQuery::Index(9)).is_none());
        assert!(w.bone_world_transform(parent, BoneQuery::Name("Head")).is_none());

        // Clear additive bone override -> returns to pure clip rotation R_y(180deg).
        w.clear_bone_override(e, Some(BoneQuery::Name("Head")));
        let (_, brot_cleared) = w
            .bone_world_transform(e, BoneQuery::Name("Head"))
            .expect("cleared bone world transform");
        let expected_pure = quat::to_matrix(quat::from_axis_angle(
            [0.0, 1.0, 0.0],
            std::f32::consts::PI,
        ));
        let actual_pure = quat::to_matrix(brot_cleared);
        for k in 0..16 {
            assert!((actual_pure[k] - expected_pure[k]).abs() < 1e-4);
        }

        // 4. Spatial pose cache key distinguishes crossfades and additive vs replace bone overrides.
        let anim_a = w.anim_state[slot].as_ref().unwrap().clone();
        w.set_bone_override(
            e,
            BoneQuery::Name("Head"),
            delta_pitch,
            nux_model3d::BoneOverrideMode::Replace,
            1.0,
        );
        let key_rep = Scene3dWorld::spatial_pose_cache_key(
            7,
            false,
            w.anim_state[slot].as_ref().unwrap(),
            &[],
        );
        w.set_bone_override(
            e,
            BoneQuery::Name("Head"),
            delta_pitch,
            nux_model3d::BoneOverrideMode::Additive,
            1.0,
        );
        let key_add = Scene3dWorld::spatial_pose_cache_key(
            7,
            false,
            w.anim_state[slot].as_ref().unwrap(),
            &[],
        );
        assert_ne!(key_rep, key_add);
        let key_plain = Scene3dWorld::spatial_pose_cache_key(7, false, &anim_a, &[]);
        assert_ne!(key_plain, key_add);
    }

    #[test]
    fn mascot_luau_apis_crossfade_additive_bones_sockets_and_morph_clear() {
        use crate::scene::Scene;

        let glb = build_rigged_morphed_mascot_glb();
        let luau = r#"
            return function(scene)
                local m = scene:model("mascot.glb")
                local emptyModel = scene:model("plain.glb")
                local morphs = m:morphNames()
                local emptyMorphs = emptyModel:morphNames()
                scene:emit("morph_count", #morphs)
                scene:emit("morph_1", morphs[1] or "")
                scene:emit("morph_2", morphs[2] or "")
                scene:emit("empty_morphs", #emptyMorphs)

                local e = scene:spawn(m, { position = vector.create(1, 0, 0) })
                local boxEnt = scene:spawn(Mesh3D.box(1, 1, 1))
                local plainEnt = scene:spawn(emptyModel)

                -- Nil checks for missing bones and skeletonless entities
                scene:emit("nil_box", boxEnt:boneWorldPosition("Head") == nil and boxEnt:boneWorldRotation("Head") == nil)
                scene:emit("nil_plain_idx", plainEnt:boneWorldPosition(0) == nil)
                scene:emit("nil_missing", e:boneWorldPosition("DoesNotExist") == nil and e:boneWorldRotation("DoesNotExist") == nil)

                -- Play Idle, then crossfade to Wave over 0.4s with linear easing
                e:playClip("Idle")
                e:crossfadeClip("Wave", 0.4, { loop = true, speed = 1.0, easing = "linear" })

                -- Additive bone euler (both 4-arg+opts and vec3+opts) + non-finite weight guard
                e:setBoneEuler("Head", math.pi * 0.5, 0, 0, { additive = true, weight = 0.5 })
                e:setBoneEuler("Head", 1, 2, 3, { additive = true, weight = 0/0 }) -- ignored!

                -- Set indexed + named morph overrides
                e:setMorphWeight(0, 0.15)
                e:setMorphWeight("Smile", 0.25)

                local stepCount = 0
                return {
                    advance = function(self, dt)
                        stepCount += 1
                        if stepCount == 1 then
                            -- After 0.2s crossfade midpoint: Head local y=3 -> world (1, 1+3, 0) = (1, 4, 0)
                            local p = e:boneWorldPosition("Head")
                            local r = e:boneWorldRotation("Head")
                            scene:emit("mid_x", p.x)
                            scene:emit("mid_y", p.y)
                            scene:emit("has_rot", r ~= nil and type(r.w) == "number")
                            -- Clear single morph by index, keep Smile
                            e:clearMorphWeight(0)
                            -- Interrupt mid-flight into Jump over 0.2s
                            e:crossfadeClip(2, 0.2)
                        elseif stepCount == 2 then
                            -- After 0.25s more, crossfade to Jump completed!
                            -- Clear Smile morph and all bone overrides
                            e:clearMorphWeight("Smile")
                            e:clearBoneOverride("Head")
                            -- Move entity and immediately query boneWorldPosition (no 1-frame lag)
                            e:setPosition(5, 0, 0)
                            local p = e:boneWorldPosition(1)
                            scene:emit("end_x", p.x)
                            scene:emit("end_y", p.y)
                            -- Test clearMorphWeight() with no args clears everything
                            e:setMorphWeight(0, 0.9)
                            e:setMorphWeight("Smile", 0.9)
                            e:clearMorphWeight()
                            return false
                        end
                        return true
                    end,
                }
            end
        "#;

        let plain_glb = build_test_glb_with_materials_and_unnamed_anim(&["Body"], false);
        let mut s = Scene::with_size(300.0, 300.0);
        s.register_model3d_asset(10, "mascot.glb", &glb)
            .expect("mascot glb");
        s.register_model3d_asset(11, "plain.glb", &plain_glb)
            .expect("plain glb");
        s.register_script_bytecode(1, "mascot.luau", compile_luau(luau));
        s.apply_command_buffer(&build_scene3d_box_batch(1, false))
            .expect("apply");

        let r0 = s.step(0.2);
        assert!(
            s.scene3d.entry(Scene3dId(0)).unwrap().last_error.is_none(),
            "script error: {:?}",
            s.scene3d.entry(Scene3dId(0)).unwrap().last_error
        );
        assert!(r0.script_events.iter().any(|e| {
            e.name == "morph_count" && e.payload == ScriptEventPayload::Number(2.0)
        }));
        assert!(r0.script_events.iter().any(|e| {
            e.name == "morph_1" && e.payload == ScriptEventPayload::String("Blink".to_owned())
        }));
        assert!(r0.script_events.iter().any(|e| {
            e.name == "morph_2" && e.payload == ScriptEventPayload::String("Smile".to_owned())
        }));
        assert!(r0.script_events.iter().any(|e| {
            e.name == "empty_morphs" && e.payload == ScriptEventPayload::Number(0.0)
        }));
        assert!(r0.script_events.iter().any(|e| {
            e.name == "nil_box" && e.payload == ScriptEventPayload::Bool(true)
        }));
        assert!(r0.script_events.iter().any(|e| {
            e.name == "nil_plain_idx" && e.payload == ScriptEventPayload::Bool(true)
        }));
        assert!(r0.script_events.iter().any(|e| {
            e.name == "nil_missing" && e.payload == ScriptEventPayload::Bool(true)
        }));
        let mid_y = r0.script_events.iter().find_map(|e| match (&e.name[..], &e.payload) {
            ("mid_y", ScriptEventPayload::Number(v)) => Some(*v),
            _ => None,
        });
        assert!(
            mid_y.is_some_and(|v| (v - 4.0).abs() < 1e-3),
            "expected crossfade midpoint Head world y == 4.0, got {mid_y:?}"
        );
        assert!(r0.script_events.iter().any(|e| {
            e.name == "has_rot" && e.payload == ScriptEventPayload::Bool(true)
        }));
        // After step 1: index 0 cleared, named "Smile" still present; additive override weight 0.5 intact.
        {
            let w = s.scene3d.entry(Scene3dId(0)).unwrap().world.borrow();
            let anim = w.anim_state[0].as_ref().expect("anim state");
            assert_eq!(anim.morph_overrides.len(), 1);
            assert!(matches!(
                &anim.morph_overrides[0],
                nux_model3d::MorphWeightOverride::Named(n, wt) if n == "Smile" && (*wt - 0.25).abs() < 1e-5
            ));
            assert_eq!(anim.bone_overrides.len(), 1);
            assert_eq!(anim.bone_overrides[0].mode, nux_model3d::BoneOverrideMode::Additive);
            assert!((anim.bone_overrides[0].weight - 0.5).abs() < 1e-5);
        }

        // Step 2: advance 0.25s completes interrupted crossfade into Jump (Head local T=(2,6,0), Root=(0,1,0), entity=(5,0,0) -> world (7, 7, 0)).
        let r1 = s.step(0.25);
        assert!(
            s.scene3d.entry(Scene3dId(0)).unwrap().last_error.is_none(),
            "script error step 2: {:?}",
            s.scene3d.entry(Scene3dId(0)).unwrap().last_error
        );
        let end_x = r1.script_events.iter().find_map(|e| match (&e.name[..], &e.payload) {
            ("end_x", ScriptEventPayload::Number(v)) => Some(*v),
            _ => None,
        });
        let end_y = r1.script_events.iter().find_map(|e| match (&e.name[..], &e.payload) {
            ("end_y", ScriptEventPayload::Number(v)) => Some(*v),
            _ => None,
        });
        assert!(
            end_x.is_some_and(|v| (v - 7.0).abs() < 1e-3),
            "expected Jump Head world x == 7.0, got {end_x:?}"
        );
        assert!(
            end_y.is_some_and(|v| (v - 7.0).abs() < 1e-3),
            "expected Jump Head world y == 7.0, got {end_y:?}"
        );
        {
            let w = s.scene3d.entry(Scene3dId(0)).unwrap().world.borrow();
            let anim = w.anim_state[0].as_ref().expect("anim state");
            assert!(anim.crossfade.is_none(), "completed crossfade must be cleared");
            assert!(anim.bone_overrides.is_empty(), "clearBoneOverride must clear additive override");
            assert!(anim.morph_overrides.is_empty(), "clearMorphWeight() must clear all morph overrides");
        }
    }

    #[test]
    fn review_round1_regressions_indexed_clip_reload_dup_joint_clear_and_fractional_morph_clear() {
        use std::f32::consts::FRAC_PI_2;
        use crate::scene::Scene;

        let glb = build_rigged_morphed_mascot_glb();
        let luau = r#"
            return function(scene)
                local m = scene:model("mascot.glb")
                local e = scene:spawn(m)
                -- Out-of-range indexed clip must stay None after reload (never snap to clip 0!)
                e:crossfadeClip(99, 0.3)
                -- Fractional morph index 0.9 must NOT clear target 0!
                e:setMorphWeight(0, 0.7)
                e:clearMorphWeight(0.9)
                return {}
            end
        "#;
        let mut s = Scene::with_size(300.0, 300.0);
        s.register_model3d_asset(20, "mascot.glb", &glb)
            .expect("mascot glb");
        s.register_script_bytecode(1, "r1.luau", compile_luau(luau));
        s.apply_command_buffer(&build_scene3d_box_batch(1, false))
            .expect("apply");
        let _ = s.step(0.016);
        {
            let w = s.scene3d.entry(Scene3dId(0)).unwrap().world.borrow();
            let anim = w.anim_state[0].as_ref().expect("anim");
            assert_eq!(anim.clip_index, None);
            assert_eq!(anim.clip_selector, Some(OwnedClipSelector::Index(99)));
            assert_eq!(
                anim.morph_overrides.len(),
                1,
                "fractional clearMorphWeight(0.9) must not clear morph index 0"
            );
        }
        // Reload same model: clip 99 must remain None (not resolve to clip 0)!
        s.register_model3d_asset(20, "mascot.glb", &glb)
            .expect("reload mascot glb");
        {
            let w = s.scene3d.entry(Scene3dId(0)).unwrap().world.borrow();
            let anim = w.anim_state[0].as_ref().expect("anim after reload");
            assert_eq!(
                anim.clip_index, None,
                "out-of-range indexed clip selector must not become clip 0 on reload"
            );
            assert!(!anim.playing);
        }

        // Duplicate joint names: clearing second "Head" by index must preserve first "Head"'s
        // saved named override across reload.
        let dup_glb = {
            let mut bin = Vec::new();
            for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
                bin.extend_from_slice(&f.to_le_bytes());
            }
            bin.extend_from_slice(&[0u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            for f in [1.0f32, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0] {
                bin.extend_from_slice(&f.to_le_bytes());
            }
            for _ in 0..2 {
                for f in model_math::IDENTITY {
                    bin.extend_from_slice(&f.to_le_bytes());
                }
            }
            let json_str = format!(
                r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}},{{"buffer":0,"byteOffset":36,"byteLength":12}},{{"buffer":0,"byteOffset":48,"byteLength":48}},{{"buffer":0,"byteOffset":96,"byteLength":128}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}},{{"bufferView":1,"componentType":5121,"count":3,"type":"VEC4"}},{{"bufferView":2,"componentType":5126,"count":3,"type":"VEC4"}},{{"bufferView":3,"componentType":5126,"count":2,"type":"MAT4"}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0,"JOINTS_0":1,"WEIGHTS_0":2}}}}]}}],"skins":[{{"joints":[1,2],"inverseBindMatrices":3}}],"nodes":[{{"mesh":0,"skin":0}},{{"name":"Head"}},{{"name":"Head"}}],"scenes":[{{"nodes":[0,1,2]}}],"scene":0}}"#,
                bin.len()
            );
            let mut json = json_str.into_bytes();
            while json.len() % 4 != 0 {
                json.push(b' ');
            }
            let total = 12 + 8 + json.len() + 8 + bin.len();
            let mut out = Vec::with_capacity(total);
            out.extend_from_slice(b"glTF");
            out.extend_from_slice(&2u32.to_le_bytes());
            out.extend_from_slice(&(total as u32).to_le_bytes());
            out.extend_from_slice(&(json.len() as u32).to_le_bytes());
            out.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
            out.extend_from_slice(&json);
            out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
            out.extend_from_slice(&0x004E_4942u32.to_le_bytes());
            out.extend_from_slice(&bin);
            out
        };
        // Duplicate joint names:
        // (a) An uncleared indexed override on the second "Head" (joint 1 -> node 2) MUST survive reload.
        // (b) Clearing the second "Head" by index preserves the first "Head"'s named override across reload.
        let mut s2 = Scene::with_size(300.0, 300.0);
        s2.register_model3d_asset(21, "dup.glb", &dup_glb)
            .expect("dup glb");
        s2.register_script_bytecode(
            1,
            "dup.luau",
            compile_luau(
                r#"
                return function(scene)
                    local e = scene:spawn(scene:model("dup.glb"))
                    e:setBoneEuler("Head", 0, math.pi * 0.5, 0, { additive = true, weight = 0.75 })
                    e:setBoneEuler(1, 0.2, 0, 0, { additive = true, weight = 0.5 })
                    return {
                        clearSecond = function(self)
                            e:clearBoneOverride(1)
                        end,
                    }
                end
                "#,
            ),
        );
        s2.apply_command_buffer(&build_scene3d_box_batch(1, false))
            .expect("apply");
        let _ = s2.step(0.016);
        // Reload BEFORE clearing: BOTH node 1 (named "Head") and node 2 (indexed joint 1) survive!
        s2.register_model3d_asset(21, "dup.glb", &dup_glb)
            .expect("reload dup glb while both active");
        {
            let w = s2.scene3d.entry(Scene3dId(0)).unwrap().world.borrow();
            let anim = w.anim_state[0].as_ref().expect("anim after first reload");
            assert_eq!(
                anim.bone_overrides.len(),
                2,
                "indexed override on second duplicate-name joint must survive model reload"
            );
            assert!(anim.bone_overrides.iter().any(|o| o.node == 1));
            assert!(anim.bone_overrides.iter().any(|o| o.node == 2 && (o.weight - 0.5).abs() < 1e-5));
        }
        // Now clear second "Head" (joint index 1) and reload again: first "Head" survives!
        {
            let mut w = s2.scene3d.entry(Scene3dId(0)).unwrap().world.borrow_mut();
            let h = Entity3dHandle {
                slot: 0,
                generation: w.generation[0],
            };
            w.clear_bone_override(h, Some(BoneQuery::Index(1)));
        }
        s2.register_model3d_asset(21, "dup.glb", &dup_glb)
            .expect("reload dup glb after clear");
        {
            let w = s2.scene3d.entry(Scene3dId(0)).unwrap().world.borrow();
            let anim = w.anim_state[0].as_ref().expect("anim after dup reload");
            assert_eq!(anim.bone_overrides.len(), 1);
            assert_eq!(anim.bone_overrides[0].node, 1);
            assert_eq!(
                anim.bone_overrides[0].mode,
                nux_model3d::BoneOverrideMode::Additive
            );
            assert!((anim.bone_overrides[0].weight - 0.75).abs() < 1e-5);
            let expected = quat::from_euler_yxz(0.0, FRAC_PI_2, 0.0);
            for k in 0..4 {
                assert!((anim.bone_overrides[0].rotation[k] - expected[k]).abs() < 1e-4);
            }
        }
    }

    #[test]
    fn prewarm_registered_materials_prioritizes_mounted_then_deferred_and_resets_on_ore_switch() {
        use nux_ore_metal::context::{
            Context, ContextApi, FrameDescriptor, ShaderPrewarmPipelineHint, ShaderTarget,
        };
        use nux_ore_metal::gpu_resource::AnyResourceHandle;
        use nux_ore_metal::render_pass::RenderPassApi;
        use nux_ore_metal::types::{
            BindGroupDesc, BindGroupLayoutDesc, BufferDesc, Features, PipelineDesc, RenderPassDesc,
            SamplerDesc, ShaderModuleDesc, TextureDesc, TextureViewDesc,
        };
        use nux_render_api::{
            ColorInt, GpuCanvasShaderProvenance, NullFactory, OreContextHandle, RenderBuffer,
            RenderBufferFlags, RenderBufferType, RenderImage, RenderPaint, RenderPath,
            RenderShader, ShaderGeometryKind, ShaderInterface, ShaderReadFlags,
        };
        use std::ffi::c_void;

        struct PrewarmStubOre {
            base: Context,
            target: ShaderTarget,
            /// Recorded `(blend_enabled, instanced)` pairs per admitted prewarm hint.
            calls: Rc<RefCell<Vec<(bool, bool)>>>,
            admit_limit: Rc<Cell<usize>>,
        }
        impl ContextApi for PrewarmStubOre {
            fn contextBase(&self) -> &Context {
                &self.base
            }
            fn features(&self) -> Features {
                self.base.features()
            }
            fn lastError(&self) -> String {
                self.base.lastError()
            }
            fn clearLastError(&self) {
                self.base.clearLastError();
            }
            fn setLastError(&self, m: &str) {
                self.base.setLastError(m);
            }
            fn makeBuffer(&mut self, _: &BufferDesc<'_>) -> Option<AnyResourceHandle> {
                None
            }
            fn makeTexture(&mut self, _: &TextureDesc<'_>) -> Option<AnyResourceHandle> {
                None
            }
            fn makeTextureViewImpl(&mut self, _: &TextureViewDesc<'_>) -> Option<AnyResourceHandle> {
                None
            }
            fn makeSampler(&mut self, _: &SamplerDesc<'_>) -> Option<AnyResourceHandle> {
                None
            }
            fn makeShaderModule(&mut self, _: &ShaderModuleDesc<'_>) -> Option<AnyResourceHandle> {
                None
            }
            fn makeBindGroupLayout(
                &mut self,
                _: &BindGroupLayoutDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                None
            }
            fn makePipeline(
                &mut self,
                _: &PipelineDesc<'_>,
                _: Option<&mut String>,
            ) -> Option<AnyResourceHandle> {
                None
            }
            fn makeBindGroup(&mut self, _: &BindGroupDesc<'_>) -> Option<AnyResourceHandle> {
                None
            }
            fn beginRenderPass(
                &mut self,
                _: &RenderPassDesc<'_>,
                _: Option<&mut String>,
            ) -> Option<Box<dyn RenderPassApi>> {
                None
            }
            fn beginFrame(&mut self, _: &FrameDescriptor) {}
            fn endFrame(&mut self) {}
            fn waitForGPU(&mut self) {}
            #[allow(unsafe_code)]
            unsafe fn wrapCanvasTexture(&mut self, _: *mut c_void) -> Option<AnyResourceHandle> {
                None
            }
            #[allow(unsafe_code)]
            unsafe fn wrapRiveTexture(
                &mut self,
                _: *mut c_void,
                _: u32,
                _: u32,
            ) -> Option<AnyResourceHandle> {
                None
            }
            fn shaderTarget(&self) -> ShaderTarget {
                self.target
            }
            fn supportsShaderPrewarm(&self) -> bool {
                true
            }
            fn prewarmShaderSource(
                &mut self,
                _code: &[u8],
                hint: Option<&ShaderPrewarmPipelineHint>,
            ) -> bool {
                let remaining = self.admit_limit.get();
                if remaining == 0 {
                    return false;
                }
                self.admit_limit.set(remaining - 1);
                let blend_enabled = hint.is_some_and(|h| h.color_targets[0].blendEnabled);
                let instanced = hint.is_some_and(|h| h.vertex_buffers.len() == 2);
                self.calls.borrow_mut().push((blend_enabled, instanced));
                true
            }
        }

        struct OreFactory {
            inner: NullFactory,
            ore: OreContextHandle,
        }
        impl Factory for OreFactory {
            fn ore(&mut self) -> Option<OreContextHandle> {
                Some(Rc::clone(&self.ore))
            }
            fn make_render_buffer(
                &mut self,
                t: RenderBufferType,
                f: RenderBufferFlags,
                s: usize,
            ) -> Box<dyn RenderBuffer> {
                self.inner.make_render_buffer(t, f, s)
            }
            fn make_linear_gradient(
                &mut self,
                sx: f32,
                sy: f32,
                ex: f32,
                ey: f32,
                c: &[ColorInt],
                st: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_linear_gradient(sx, sy, ex, ey, c, st)
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                r: f32,
                c: &[ColorInt],
                st: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_radial_gradient(cx, cy, r, c, st)
            }
            fn make_render_path(
                &mut self,
                p: nux_render_api::RawPath,
                fr: nux_render_api::FillRule,
            ) -> Box<dyn RenderPath> {
                self.inner.make_render_path(p, fr)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                self.inner.make_render_paint()
            }
            fn decode_image(
                &mut self,
                b: &[u8],
            ) -> Result<Box<dyn RenderImage>, nux_render_api::ImageDecodeError> {
                self.inner.decode_image(b)
            }
        }

        // Match the active platform's sliced `scene3d_pbr_shader_rstb()` profile so
        // this test succeeds on default macOS/Linux/Wasm (WGSL), iOS (AppleMetal),
        // and Android (AndroidVulkan) builds alike.
        const SCENE3D_PBR_APPLE_METAL_SHA256: [u8; 32] = [
            0xbb, 0xf4, 0x32, 0x4f, 0xcf, 0xbd, 0x55, 0x19, 0x6c, 0x8b, 0x3a, 0x01, 0x5a, 0x4d,
            0x44, 0x2a, 0x06, 0x07, 0xb2, 0xc8, 0x83, 0x67, 0xd9, 0x4f, 0x9f, 0x6a, 0x6f, 0xa7,
            0x20, 0x59, 0xc8, 0xb0,
        ];
        const SCENE3D_PBR_ANDROID_VULKAN_SHA256: [u8; 32] = [
            0x94, 0x32, 0x39, 0x59, 0x39, 0x26, 0x60, 0x76, 0x94, 0x72, 0xb3, 0x52, 0x33, 0xf2,
            0xc5, 0x02, 0x33, 0xb9, 0x38, 0xcb, 0x15, 0xf9, 0x78, 0x24, 0xf6, 0xcc, 0xdb, 0xf4,
            0xe6, 0xe8, 0xfe, 0xb9,
        ];
        let rstb = scene3d_pbr_shader_rstb();
        let (target_profile, provenance) = if cfg!(target_os = "ios")
            && !cfg!(any(
                feature = "builtin-shaders-all",
                feature = "builtin-shaders-wgsl",
                feature = "builtin-shaders-spirv"
            )) {
            #[allow(unsafe_code)]
            let prov = unsafe {
                GpuCanvasShaderProvenance::for_verified_artifact_digest_unchecked(
                    rstb.len() as u64,
                    SCENE3D_PBR_APPLE_METAL_SHA256,
                )
            };
            (ShaderTarget::msl, Some(prov))
        } else if cfg!(target_os = "android")
            && !cfg!(any(
                feature = "builtin-shaders-all",
                feature = "builtin-shaders-wgsl"
            ))
        {
            #[allow(unsafe_code)]
            let prov = unsafe {
                GpuCanvasShaderProvenance::for_verified_artifact_digest_unchecked(
                    rstb.len() as u64,
                    SCENE3D_PBR_ANDROID_VULKAN_SHA256,
                )
            };
            (ShaderTarget::spirv, Some(prov))
        } else {
            (ShaderTarget::wgsl, None)
        };

        let make_mat_asset = |id: u32, name: &str, alpha_mode: u8| RegisteredShaderAsset {
            asset_id: id,
            name: name.to_owned(),
            artifact_bytes: std::sync::Arc::from(rstb),
            provenance: provenance.clone(),
            interface: ShaderInterface {
                hook_kind: ShaderHookKind::Material3d,
                geometry: ShaderGeometryKind::Quad,
                reads: ShaderReadFlags::default(),
                ubo_size: 0,
                fields: Vec::new(),
                textures: Vec::new(),
                passes: Vec::new(),
                material_flags: Material3dFlags {
                    alpha_mode,
                    ..Material3dFlags::default()
                },
            },
        };

        let mut tbl = Scene3dTable::new();
        tbl.sync_shader_asset(make_mat_asset(
            10,
            "deferred_a.wgsl",
            Material3dFlags::ALPHA_OPAQUE,
        ));
        tbl.sync_shader_asset(make_mat_asset(
            20,
            "mounted_b.wgsl",
            Material3dFlags::ALPHA_BLEND,
        ));

        // Mount a `<scene3d>` referencing asset 20 (blendEnabled=true) while asset 10
        // (blendEnabled=false) remains deferred.
        let sid = tbl.alloc_scene3d(NodeIdx(1), None);
        {
            let mut w = tbl.entry(sid).unwrap().world.borrow_mut();
            w.materials.push(MaterialInstanceEntry {
                generation: 1,
                alive: true,
                shader_asset_id: 20,
                shader_ref: ScriptAssetRef::Id(20),
                uniform_values: SharedStringMap::new(),
                ubo_bytes: Vec::new(),
                alpha_mode_override: None,
                double_sided_override: None,
                image_bindings: SharedU64Map::new(),
                video_bindings: SharedU64Map::new(),
                shader_flags: Material3dFlags {
                    alpha_mode: Material3dFlags::ALPHA_BLEND,
                    ..Material3dFlags::default()
                },
                uses_time: false,
                supports_instancing: true,
            });
        }

        let calls1 = Rc::new(RefCell::new(Vec::new()));
        let limit1 = Rc::new(Cell::new(1)); // Admit only 1 slot first to verify bounded-capacity retry.
        let mut feats1 = Features::default();
        feats1.maxSamples = 1;
        let ore1: OreContextHandle = Rc::new(RefCell::new(PrewarmStubOre {
            base: nux_ore_metal::new_context_backend_base(feats1, None),
            target: target_profile,
            calls: Rc::clone(&calls1),
            admit_limit: Rc::clone(&limit1),
        }));
        let mut fac1 = OreFactory {
            inner: NullFactory,
            ore: Rc::clone(&ore1),
        };
        let pack_key = |aid: u32, bm: Scene3dBlendMode, instanced: bool, samples: u32| {
            Scene3dTable::pack_prewarm_key(aid, bm, instanced, samples)
        };
        // First call: only mounted active asset 20 (AlphaBlend, non-instanced) fits;
        // secondary instanced + deferred asset 10 are declined and NOT marked prewarmed.
        tbl.prewarm_registered_materials(&mut fac1);
        assert_eq!(
            *calls1.borrow(),
            vec![(true, false)],
            "mounted active Material3d asset (blend=true, instanced=false) must enqueue first"
        );
        assert!(
            tbl.prewarmed_materials
                .contains(&pack_key(20, Scene3dBlendMode::AlphaBlend, false, 1))
        );
        assert!(!tbl.deferred_prewarm_done);

        // Once capacity opens up, the next frame retries and admits secondary instanced
        // for mounted asset 20 followed by deferred canonical asset 10.
        limit1.set(usize::MAX);
        tbl.prewarm_registered_materials(&mut fac1);
        assert_eq!(
            *calls1.borrow(),
            vec![(true, false), (true, true), (false, false)],
            "secondary instanced mounted variant then deferred canonical asset must be admitted"
        );
        assert!(
            tbl.prewarmed_materials
                .contains(&pack_key(20, Scene3dBlendMode::AlphaBlend, true, 1))
        );
        assert!(
            tbl.prewarmed_materials
                .contains(&pack_key(10, Scene3dBlendMode::Opaque, false, 1))
        );
        assert!(tbl.deferred_prewarm_done);

        // Second call on same ORE context is a zero-work no-op.
        tbl.prewarm_registered_materials(&mut fac1);
        assert_eq!(calls1.borrow().len(), 3);

        // Creating a second material sharing mounted shader asset 20 with a
        // different blend mode (Opaque) enqueues both its active non-instanced
        // and secondary instanced Opaque PSO variants (AlphaBlend already warm).
        {
            let mut w = tbl.entry(sid).unwrap().world.borrow_mut();
            w.materials.push(MaterialInstanceEntry {
                generation: 1,
                alive: true,
                shader_asset_id: 20,
                shader_ref: ScriptAssetRef::Id(20),
                uniform_values: SharedStringMap::new(),
                ubo_bytes: Vec::new(),
                alpha_mode_override: Some(Material3dFlags::ALPHA_OPAQUE),
                double_sided_override: None,
                image_bindings: SharedU64Map::new(),
                video_bindings: SharedU64Map::new(),
                shader_flags: Material3dFlags {
                    alpha_mode: Material3dFlags::ALPHA_BLEND,
                    ..Material3dFlags::default()
                },
                uses_time: false,
                supports_instancing: true,
            });
        }
        tbl.prewarm_registered_materials(&mut fac1);
        assert_eq!(
            *calls1.borrow(),
            vec![
                (true, false),
                (true, true),
                (false, false),
                (false, false),
                (false, true),
            ],
            "distinct blend mode sharing shader asset 20 must enqueue active + instanced PSO hints"
        );
        assert!(
            tbl.prewarmed_materials
                .contains(&pack_key(20, Scene3dBlendMode::Opaque, false, 1))
        );
        assert!(
            tbl.prewarmed_materials
                .contains(&pack_key(20, Scene3dBlendMode::Opaque, true, 1))
        );

        // Updating asset 10 invalidates ONLY asset 10 and re-warms it on next call.
        tbl.sync_shader_asset(make_mat_asset(
            10,
            "deferred_a.wgsl",
            Material3dFlags::ALPHA_OPAQUE,
        ));
        assert!(!tbl.deferred_prewarm_done);
        assert!(
            !tbl.prewarmed_materials
                .contains(&pack_key(10, Scene3dBlendMode::Opaque, false, 1))
        );
        assert!(
            tbl.prewarmed_materials
                .contains(&pack_key(20, Scene3dBlendMode::AlphaBlend, false, 1))
        );
        tbl.prewarm_registered_materials(&mut fac1);
        assert_eq!(calls1.borrow().len(), 6);
        assert_eq!(*calls1.borrow().last().unwrap(), (false, false));
        assert!(tbl.deferred_prewarm_done);

        // Mounting an opaque asset (30) with an AlphaBlend override must enqueue
        // the mounted AlphaBlend (non-instanced, then instanced) variants first
        // AND still warm its canonical Opaque deferred variant.
        tbl.sync_shader_asset(make_mat_asset(
            30,
            "overridden_c.wgsl",
            Material3dFlags::ALPHA_OPAQUE,
        ));
        {
            let mut w = tbl.entry(sid).unwrap().world.borrow_mut();
            w.materials.push(MaterialInstanceEntry {
                generation: 1,
                alive: true,
                shader_asset_id: 30,
                shader_ref: ScriptAssetRef::Id(30),
                uniform_values: SharedStringMap::new(),
                ubo_bytes: Vec::new(),
                alpha_mode_override: Some(Material3dFlags::ALPHA_BLEND),
                double_sided_override: None,
                image_bindings: SharedU64Map::new(),
                video_bindings: SharedU64Map::new(),
                shader_flags: Material3dFlags {
                    alpha_mode: Material3dFlags::ALPHA_OPAQUE,
                    ..Material3dFlags::default()
                },
                uses_time: false,
                supports_instancing: true,
            });
        }
        let before_30 = calls1.borrow().len();
        tbl.prewarm_registered_materials(&mut fac1);
        assert_eq!(
            &calls1.borrow()[before_30..],
            &[(true, false), (true, true), (false, false)]
        );
        assert!(
            tbl.prewarmed_materials
                .contains(&pack_key(30, Scene3dBlendMode::AlphaBlend, false, 1))
        );
        assert!(
            tbl.prewarmed_materials
                .contains(&pack_key(30, Scene3dBlendMode::AlphaBlend, true, 1))
        );
        assert!(
            tbl.prewarmed_materials
                .contains(&pack_key(30, Scene3dBlendMode::Opaque, false, 1))
        );
        assert!(tbl.deferred_prewarm_done);

        // Switching to a new 4x-MSAA-capable ORE context resets memoization and
        // warms mounted active variants (Tier 1), then mounted secondary instanced
        // variants (Tier 2), then deferred canonical 4x variants (Tier 3).
        let calls2 = Rc::new(RefCell::new(Vec::new()));
        let limit2 = Rc::new(Cell::new(usize::MAX));
        let mut feats4 = Features::default();
        feats4.maxSamples = 4;
        let ore2: OreContextHandle = Rc::new(RefCell::new(PrewarmStubOre {
            base: nux_ore_metal::new_context_backend_base(feats4, None),
            target: target_profile,
            calls: Rc::clone(&calls2),
            admit_limit: Rc::clone(&limit2),
        }));
        let mut fac2 = OreFactory {
            inner: NullFactory,
            ore: Rc::clone(&ore2),
        };
        tbl.prewarm_registered_materials(&mut fac2);
        // Tier 1 (mounted active): (20, Blend, false), (20, Opaque, false), (30, Blend, false)
        // Tier 2 (secondary instanced): (20, Blend, true), (20, Opaque, true), (30, Blend, true)
        // Tier 3 (deferred canonical): (10, Opaque, false), (30, Opaque, false)
        assert_eq!(
            *calls2.borrow(),
            vec![
                (true, false),
                (false, false),
                (true, false),
                (true, true),
                (false, true),
                (true, true),
                (false, false),
                (false, false),
            ]
        );
        assert!(tbl.deferred_prewarm_done);

        // Ephemeral wrapper returning a stable `inlineReplayContext()` must NOT
        // clear prewarmed admission state across frames (matching `OwnedContext`).
        struct EphemeralWrapperOre {
            base: Context,
            inner: OreContextHandle,
        }
        impl ContextApi for EphemeralWrapperOre {
            fn contextBase(&self) -> &Context {
                &self.base
            }
            fn inlineReplayContext(&self) -> Option<WeakOreContextHandle> {
                Some(Rc::downgrade(&self.inner))
            }
            fn features(&self) -> Features {
                self.inner.borrow().features()
            }
            fn lastError(&self) -> String {
                String::new()
            }
            fn clearLastError(&self) {}
            fn setLastError(&self, _: &str) {}
            fn makeBuffer(&mut self, _: &BufferDesc<'_>) -> Option<AnyResourceHandle> {
                None
            }
            fn makeTexture(&mut self, _: &TextureDesc<'_>) -> Option<AnyResourceHandle> {
                None
            }
            fn makeTextureViewImpl(&mut self, _: &TextureViewDesc<'_>) -> Option<AnyResourceHandle> {
                None
            }
            fn makeSampler(&mut self, _: &SamplerDesc<'_>) -> Option<AnyResourceHandle> {
                None
            }
            fn makeShaderModule(&mut self, _: &ShaderModuleDesc<'_>) -> Option<AnyResourceHandle> {
                None
            }
            fn makeBindGroupLayout(
                &mut self,
                _: &BindGroupLayoutDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                None
            }
            fn makePipeline(
                &mut self,
                _: &PipelineDesc<'_>,
                _: Option<&mut String>,
            ) -> Option<AnyResourceHandle> {
                None
            }
            fn makeBindGroup(&mut self, _: &BindGroupDesc<'_>) -> Option<AnyResourceHandle> {
                None
            }
            fn beginRenderPass(
                &mut self,
                _: &RenderPassDesc<'_>,
                _: Option<&mut String>,
            ) -> Option<Box<dyn RenderPassApi>> {
                None
            }
            fn beginFrame(&mut self, _: &FrameDescriptor) {}
            fn endFrame(&mut self) {}
            fn waitForGPU(&mut self) {}
            #[allow(unsafe_code)]
            unsafe fn wrapCanvasTexture(&mut self, _: *mut c_void) -> Option<AnyResourceHandle> {
                None
            }
            #[allow(unsafe_code)]
            unsafe fn wrapRiveTexture(
                &mut self,
                _: *mut c_void,
                _: u32,
                _: u32,
            ) -> Option<AnyResourceHandle> {
                None
            }
            fn shaderTarget(&self) -> ShaderTarget {
                self.inner.borrow().shaderTarget()
            }
            fn supportsShaderPrewarm(&self) -> bool {
                self.inner.borrow().supportsShaderPrewarm()
            }
            fn hasShaderPrewarmCapacity(&self) -> bool {
                self.inner.borrow().hasShaderPrewarmCapacity()
            }
            fn hasSpeculativeShaderPrewarmCapacity(&self) -> bool {
                self.inner.borrow().hasSpeculativeShaderPrewarmCapacity()
            }
            fn prewarmShaderSource(
                &mut self,
                code: &[u8],
                hint: Option<&ShaderPrewarmPipelineHint>,
            ) -> bool {
                self.inner.borrow_mut().prewarmShaderSource(code, hint)
            }
        }
        struct EphemeralOreFactory {
            inner: NullFactory,
            underlying: OreContextHandle,
        }
        impl Factory for EphemeralOreFactory {
            fn ore(&mut self) -> Option<OreContextHandle> {
                let feats = self.underlying.borrow().features();
                Some(Rc::new(RefCell::new(EphemeralWrapperOre {
                    base: nux_ore_metal::new_context_backend_base(feats, None),
                    inner: Rc::clone(&self.underlying),
                })))
            }
            fn make_render_buffer(
                &mut self,
                t: RenderBufferType,
                f: RenderBufferFlags,
                s: usize,
            ) -> Box<dyn RenderBuffer> {
                self.inner.make_render_buffer(t, f, s)
            }
            fn make_linear_gradient(
                &mut self,
                sx: f32,
                sy: f32,
                ex: f32,
                ey: f32,
                c: &[nux_render_api::ColorInt],
                s: &[f32],
            ) -> Box<dyn nux_render_api::RenderShader> {
                self.inner.make_linear_gradient(sx, sy, ex, ey, c, s)
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                r: f32,
                c: &[nux_render_api::ColorInt],
                s: &[f32],
            ) -> Box<dyn nux_render_api::RenderShader> {
                self.inner.make_radial_gradient(cx, cy, r, c, s)
            }
            fn make_render_path(
                &mut self,
                p: nux_render_api::RawPath,
                r: nux_render_api::FillRule,
            ) -> Box<dyn nux_render_api::RenderPath> {
                self.inner.make_render_path(p, r)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn nux_render_api::RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn nux_render_api::RenderPaint> {
                self.inner.make_render_paint()
            }
            fn decode_image(
                &mut self,
                b: &[u8],
            ) -> Result<Box<dyn RenderImage>, nux_render_api::ImageDecodeError> {
                self.inner.decode_image(b)
            }
        }
        let mut fac_ephemeral = EphemeralOreFactory {
            inner: NullFactory,
            underlying: Rc::clone(&ore2),
        };
        tbl.prewarm_registered_materials(&mut fac_ephemeral);
        tbl.prewarm_registered_materials(&mut fac_ephemeral);
        assert_eq!(
            calls2.borrow().len(),
            8,
            "ephemeral wrapper over the same underlying ORE context must not re-prewarm"
        );
    }

    #[test]
    fn prewarm_registered_materials_warms_instanced_batches_and_dynamic_alpha_blend_priority() {
        use nux_ore_metal::context::{
            Context, ContextApi, FrameDescriptor, ShaderPrewarmPipelineHint, ShaderTarget,
        };
        use nux_ore_metal::gpu_resource::AnyResourceHandle;
        use nux_ore_metal::render_pass::RenderPassApi;
        use nux_ore_metal::types::{
            BindGroupDesc, BindGroupLayoutDesc, BlendFactor, BufferDesc, Features, PipelineDesc,
            RenderPassDesc, SamplerDesc, ShaderModuleDesc, TextureDesc, TextureViewDesc,
        };
        use nux_render_api::{
            ColorInt, GpuCanvasShaderProvenance, NullFactory, OreContextHandle, RenderBuffer,
            RenderBufferFlags, RenderBufferType, RenderImage, RenderPaint, RenderPath,
            RenderShader, ShaderGeometryKind, ShaderInterface, ShaderReadFlags,
        };
        use std::ffi::c_void;

        struct RecordingOre {
            base: Context,
            target: ShaderTarget,
            /// `(blend_mode_tag, vertex_entry, vb_count, speculative)`
            enqueued: Rc<RefCell<Vec<(&'static str, String, usize, bool)>>>,
        }
        impl ContextApi for RecordingOre {
            fn contextBase(&self) -> &Context {
                &self.base
            }
            fn features(&self) -> Features {
                self.base.features()
            }
            fn lastError(&self) -> String {
                self.base.lastError()
            }
            fn clearLastError(&self) {
                self.base.clearLastError();
            }
            fn setLastError(&self, m: &str) {
                self.base.setLastError(m);
            }
            fn makeBuffer(&mut self, _: &BufferDesc<'_>) -> Option<AnyResourceHandle> {
                None
            }
            fn makeTexture(&mut self, _: &TextureDesc<'_>) -> Option<AnyResourceHandle> {
                None
            }
            fn makeTextureViewImpl(&mut self, _: &TextureViewDesc<'_>) -> Option<AnyResourceHandle> {
                None
            }
            fn makeSampler(&mut self, _: &SamplerDesc<'_>) -> Option<AnyResourceHandle> {
                None
            }
            fn makeShaderModule(&mut self, _: &ShaderModuleDesc<'_>) -> Option<AnyResourceHandle> {
                None
            }
            fn makeBindGroupLayout(
                &mut self,
                _: &BindGroupLayoutDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                None
            }
            fn makePipeline(
                &mut self,
                _: &PipelineDesc<'_>,
                _: Option<&mut String>,
            ) -> Option<AnyResourceHandle> {
                None
            }
            fn makeBindGroup(&mut self, _: &BindGroupDesc<'_>) -> Option<AnyResourceHandle> {
                None
            }
            fn beginRenderPass(
                &mut self,
                _: &RenderPassDesc<'_>,
                _: Option<&mut String>,
            ) -> Option<Box<dyn RenderPassApi>> {
                None
            }
            fn beginFrame(&mut self, _: &FrameDescriptor) {}
            fn endFrame(&mut self) {}
            fn waitForGPU(&mut self) {}
            #[allow(unsafe_code)]
            unsafe fn wrapCanvasTexture(&mut self, _: *mut c_void) -> Option<AnyResourceHandle> {
                None
            }
            #[allow(unsafe_code)]
            unsafe fn wrapRiveTexture(
                &mut self,
                _: *mut c_void,
                _: u32,
                _: u32,
            ) -> Option<AnyResourceHandle> {
                None
            }
            fn shaderTarget(&self) -> ShaderTarget {
                self.target
            }
            fn supportsShaderPrewarm(&self) -> bool {
                true
            }
            fn prewarmShaderSource(
                &mut self,
                _code: &[u8],
                hint: Option<&ShaderPrewarmPipelineHint>,
            ) -> bool {
                let h = hint.expect("scene3d material prewarm provides pipeline hint");
                let ct = h.color_targets[0];
                let bm = if !ct.blendEnabled {
                    "opaque"
                } else if ct.blend.dstColor == BlendFactor::one {
                    "additive"
                } else {
                    "blend"
                };
                let ep_kind = if h.vertex_entry.starts_with("vs_main_instanced") {
                    "vs_main_instanced"
                } else {
                    "vs_main"
                };
                self.enqueued.borrow_mut().push((
                    bm,
                    ep_kind.to_owned(),
                    h.vertex_buffers.len(),
                    h.speculative,
                ));
                true
            }
        }
        struct OreFactory {
            inner: NullFactory,
            ore: OreContextHandle,
        }
        impl Factory for OreFactory {
            fn ore(&mut self) -> Option<OreContextHandle> {
                Some(Rc::clone(&self.ore))
            }
            fn make_render_buffer(
                &mut self,
                t: RenderBufferType,
                f: RenderBufferFlags,
                s: usize,
            ) -> Box<dyn RenderBuffer> {
                self.inner.make_render_buffer(t, f, s)
            }
            fn make_linear_gradient(
                &mut self,
                sx: f32,
                sy: f32,
                ex: f32,
                ey: f32,
                c: &[ColorInt],
                st: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_linear_gradient(sx, sy, ex, ey, c, st)
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                r: f32,
                c: &[ColorInt],
                st: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_radial_gradient(cx, cy, r, c, st)
            }
            fn make_render_path(
                &mut self,
                p: nux_render_api::RawPath,
                fr: nux_render_api::FillRule,
            ) -> Box<dyn RenderPath> {
                self.inner.make_render_path(p, fr)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                self.inner.make_render_paint()
            }
            fn decode_image(
                &mut self,
                b: &[u8],
            ) -> Result<Box<dyn RenderImage>, nux_render_api::ImageDecodeError> {
                self.inner.decode_image(b)
            }
        }

        // Match the active platform's sliced `scene3d_pbr_shader_rstb()` profile so
        // this test succeeds on default macOS/Linux/Wasm (WGSL), iOS (AppleMetal),
        // and Android (AndroidVulkan) builds alike.
        const SCENE3D_PBR_APPLE_METAL_SHA256: [u8; 32] = [
            0xbb, 0xf4, 0x32, 0x4f, 0xcf, 0xbd, 0x55, 0x19, 0x6c, 0x8b, 0x3a, 0x01, 0x5a, 0x4d,
            0x44, 0x2a, 0x06, 0x07, 0xb2, 0xc8, 0x83, 0x67, 0xd9, 0x4f, 0x9f, 0x6a, 0x6f, 0xa7,
            0x20, 0x59, 0xc8, 0xb0,
        ];
        const SCENE3D_PBR_ANDROID_VULKAN_SHA256: [u8; 32] = [
            0x94, 0x32, 0x39, 0x59, 0x39, 0x26, 0x60, 0x76, 0x94, 0x72, 0xb3, 0x52, 0x33, 0xf2,
            0xc5, 0x02, 0x33, 0xb9, 0x38, 0xcb, 0x15, 0xf9, 0x78, 0x24, 0xf6, 0xcc, 0xdb, 0xf4,
            0xe6, 0xe8, 0xfe, 0xb9,
        ];
        let rstb = scene3d_pbr_shader_rstb();
        let (target_profile, provenance) = if cfg!(target_os = "ios")
            && !cfg!(any(
                feature = "builtin-shaders-all",
                feature = "builtin-shaders-wgsl",
                feature = "builtin-shaders-spirv"
            )) {
            #[allow(unsafe_code)]
            let prov = unsafe {
                GpuCanvasShaderProvenance::for_verified_artifact_digest_unchecked(
                    rstb.len() as u64,
                    SCENE3D_PBR_APPLE_METAL_SHA256,
                )
            };
            (ShaderTarget::msl, Some(prov))
        } else if cfg!(target_os = "android")
            && !cfg!(any(
                feature = "builtin-shaders-all",
                feature = "builtin-shaders-wgsl"
            ))
        {
            #[allow(unsafe_code)]
            let prov = unsafe {
                GpuCanvasShaderProvenance::for_verified_artifact_digest_unchecked(
                    rstb.len() as u64,
                    SCENE3D_PBR_ANDROID_VULKAN_SHA256,
                )
            };
            (ShaderTarget::spirv, Some(prov))
        } else {
            (ShaderTarget::wgsl, None)
        };

        let make_mat_asset = |id: u32, name: &str, alpha_mode: u8| RegisteredShaderAsset {
            asset_id: id,
            name: name.to_owned(),
            artifact_bytes: std::sync::Arc::from(rstb),
            provenance: provenance.clone(),
            interface: ShaderInterface {
                hook_kind: ShaderHookKind::Material3d,
                geometry: ShaderGeometryKind::Quad,
                reads: ShaderReadFlags::default(),
                ubo_size: 0,
                fields: Vec::new(),
                textures: Vec::new(),
                passes: Vec::new(),
                material_flags: Material3dFlags {
                    alpha_mode,
                    ..Material3dFlags::default()
                },
            },
        };

        let mut tbl = Scene3dTable::new();
        tbl.sync_shader_asset(make_mat_asset(
            1,
            "moon.wgsl",
            Material3dFlags::ALPHA_OPAQUE,
        ));
        tbl.sync_shader_asset(make_mat_asset(
            2,
            "crown.wgsl",
            Material3dFlags::ALPHA_OPAQUE,
        ));
        tbl.sync_shader_asset(make_mat_asset(
            3,
            "haze.wgsl",
            Material3dFlags::ALPHA_ADD,
        ));

        let sid = tbl.alloc_scene3d(NodeIdx(1), None);
        {
            let mut w = tbl.entry(sid).unwrap().world.borrow_mut();
            // Slot 0: entity-bound opaque material (like `movingMoon`).
            w.materials.push(MaterialInstanceEntry {
                generation: 1,
                alive: true,
                shader_asset_id: 1,
                shader_ref: ScriptAssetRef::Id(1),
                uniform_values: SharedStringMap::new(),
                ubo_bytes: Vec::new(),
                alpha_mode_override: None,
                double_sided_override: None,
                image_bindings: SharedU64Map::new(),
                video_bindings: SharedU64Map::new(),
                shader_flags: Material3dFlags {
                    alpha_mode: Material3dFlags::ALPHA_OPAQUE,
                    ..Material3dFlags::default()
                },
                uses_time: false,
                supports_instancing: true,
            });
            let moon_handle = Material3dHandle {
                slot: 0,
                generation: 1,
            };
            w.alive.push(true);
            w.default_material.push(Some(moon_handle));
            w.slot_materials.push(SharedU64Map::new());
            w.named_slot_materials.push(SharedStringMap::new());

            // Slot 1: batch-bound opaque material initially hidden / 0 instances (like `crown`).
            w.materials.push(MaterialInstanceEntry {
                generation: 1,
                alive: true,
                shader_asset_id: 2,
                shader_ref: ScriptAssetRef::Id(2),
                uniform_values: SharedStringMap::new(),
                ubo_bytes: Vec::new(),
                alpha_mode_override: None,
                double_sided_override: None,
                image_bindings: SharedU64Map::new(),
                video_bindings: SharedU64Map::new(),
                shader_flags: Material3dFlags {
                    alpha_mode: Material3dFlags::ALPHA_OPAQUE,
                    ..Material3dFlags::default()
                },
                uses_time: false,
                supports_instancing: true,
            });
            w.batches.push(InstanceBatchEntry {
                generation: 1,
                alive: true,
                visible: false,
                cast_shadow: false,
                source: EntityGeometrySource::Empty,
                material: Some(Material3dHandle {
                    slot: 1,
                    generation: 1,
                }),
                max_count: 8,
                active_count: 0,
                data: Vec::new(),
                dirty: false,
                gpu_batch_id: 1,
                gpu_uploaded: false,
                revision: 1,
            });

            // Slot 2: batch-bound additive material (like `hazeLights`).
            w.materials.push(MaterialInstanceEntry {
                generation: 1,
                alive: true,
                shader_asset_id: 3,
                shader_ref: ScriptAssetRef::Id(3),
                uniform_values: SharedStringMap::new(),
                ubo_bytes: Vec::new(),
                alpha_mode_override: None,
                double_sided_override: None,
                image_bindings: SharedU64Map::new(),
                video_bindings: SharedU64Map::new(),
                shader_flags: Material3dFlags {
                    alpha_mode: Material3dFlags::ALPHA_ADD,
                    ..Material3dFlags::default()
                },
                uses_time: false,
                supports_instancing: true,
            });
            w.batches.push(InstanceBatchEntry {
                generation: 1,
                alive: true,
                visible: true,
                cast_shadow: false,
                source: EntityGeometrySource::Empty,
                material: Some(Material3dHandle {
                    slot: 2,
                    generation: 1,
                }),
                max_count: 16,
                active_count: 16,
                data: Vec::new(),
                dirty: false,
                gpu_batch_id: 2,
                gpu_uploaded: false,
                revision: 1,
            });
        }

        let enqueued = Rc::new(RefCell::new(Vec::new()));
        let mut feats = Features::default();
        feats.maxSamples = 4;
        let ore: OreContextHandle = Rc::new(RefCell::new(RecordingOre {
            base: nux_ore_metal::new_context_backend_base(feats, None),
            target: target_profile,
            enqueued: Rc::clone(&enqueued),
        }));
        let mut fac = OreFactory {
            inner: NullFactory,
            ore,
        };
        tbl.prewarm_registered_materials(&mut fac);

        let recorded = enqueued.borrow();
        let summary: Vec<(&str, &str, usize, bool)> = recorded
            .iter()
            .map(|(bm, ep, vbs, spec)| (*bm, ep.as_str(), *vbs, *spec))
            .collect();
        // Tier 1 (Frame-0 exact active, speculative=false):
        //   moon: (opaque, vs_main, 1), crown: (opaque, vs_main_instanced, 2),
        //   haze: (additive, vs_main_instanced, 2)
        // Tier 2a (dynamic AlphaBlend for active usages, speculative=true):
        //   moon: (blend, vs_main, 1), crown: (blend, vs_main_instanced, 2),
        //   haze: (blend, vs_main_instanced, 2)
        // Tier 2b (secondary instanced for entity-only moon, speculative=true):
        //   moon: (opaque, vs_main_instanced, 2)
        // Tier 3 (deferred canonical non-instanced defaults for batch-only crown & haze, speculative=true):
        //   crown: (opaque, vs_main, 1), haze: (additive, vs_main, 1)
        assert_eq!(
            summary,
            vec![
                ("opaque", "vs_main", 1, false),
                ("opaque", "vs_main_instanced", 2, false),
                ("additive", "vs_main_instanced", 2, false),
                ("blend", "vs_main", 1, true),
                ("blend", "vs_main_instanced", 2, true),
                ("blend", "vs_main_instanced", 2, true),
                ("opaque", "vs_main_instanced", 2, true),
                ("opaque", "vs_main", 1, true),
                ("additive", "vs_main", 1, true),
            ]
        );
        // Steady-state warm frame reuses cached O(1) binding masks with zero new enqueues.
        let count_after_warm = recorded.len();
        drop(recorded);
        assert!(tbl.entry(sid).unwrap().cached_prewarm_masks.valid);
        assert!(tbl.entry(sid).unwrap().cached_prewarm_masks.contains_batch(1));
        assert!(tbl.entry(sid).unwrap().cached_prewarm_masks.contains_batch(2));
        assert!(tbl.entry(sid).unwrap().cached_prewarm_masks.contains_entity(0));
        tbl.prewarm_registered_materials(&mut fac);
        assert_eq!(enqueued.borrow().len(), count_after_warm);

        // Destroying batch 1 bumps `material_binding_revision` and updates cached masks on next pass.
        tbl.entry(sid)
            .unwrap()
            .world
            .borrow_mut()
            .destroy_batch(Batch3dHandle {
                slot: 0,
                generation: 1,
            });
        tbl.prewarm_registered_materials(&mut fac);
        assert!(!tbl.entry(sid).unwrap().cached_prewarm_masks.contains_batch(1));
        assert!(tbl.entry(sid).unwrap().cached_prewarm_masks.contains_batch(2));

        // Switching moon (slot 0) from Opaque -> AlphaBlend promotes its
        // previously speculative `(blend, vs_main, 1)` entry to Active
        // (`speculative == false`) on the first active frame, then stops.
        let before_promote = enqueued.borrow().len();
        tbl.entry(sid).unwrap().world.borrow_mut().materials[0].alpha_mode_override =
            Some(Material3dFlags::ALPHA_BLEND);
        tbl.prewarm_registered_materials(&mut fac);
        {
            let recorded = enqueued.borrow();
            let promoted: Vec<(&str, &str, usize, bool)> = recorded[before_promote..]
                .iter()
                .map(|(bm, ep, vbs, spec)| (*bm, ep.as_str(), *vbs, *spec))
                .collect();
            assert!(
                promoted.contains(&("blend", "vs_main", 1, false)),
                "previously speculative AlphaBlend variant must be promoted to Active on setAlphaMode(\"blend\")"
            );
        }
        let after_promote = enqueued.borrow().len();
        tbl.prewarm_registered_materials(&mut fac);
        assert_eq!(
            enqueued.borrow().len(),
            after_promote,
            "promoted Active variant must not re-enqueue on subsequent frames"
        );
    }

    #[cfg(target_vendor = "apple")]
    #[test]
    fn mid_animation_set_alpha_mode_blend_hits_warm_metal_pso_cache_with_zero_sync_compiles() {
        use nux_ore_metal::metal::context::ContextMetal;
        use nux_render_api::{
            ColorInt, CustomMaterialPrepareSpec, CustomMaterialVariantSpec,
            GpuCanvasShaderProvenance, NullFactory, OreContextHandle, RenderBuffer,
            RenderBufferFlags, RenderBufferType, RenderImage, RenderPaint, RenderPath,
            RenderShader, ShaderGeometryKind, ShaderInterface, ShaderReadFlags,
        };

        let Some(metal_ctx) = ContextMetal::make_system_default() else {
            return;
        };
        let metal_rc: Rc<RefCell<ContextMetal>> = Rc::new(RefCell::new(*metal_ctx));
        let ore_handle: OreContextHandle = metal_rc.clone();

        struct LiveMetalFactory {
            inner: NullFactory,
            ore: OreContextHandle,
        }
        impl Factory for LiveMetalFactory {
            fn ore(&mut self) -> Option<OreContextHandle> {
                Some(Rc::clone(&self.ore))
            }
            fn make_render_buffer(
                &mut self,
                t: RenderBufferType,
                f: RenderBufferFlags,
                s: usize,
            ) -> Box<dyn RenderBuffer> {
                self.inner.make_render_buffer(t, f, s)
            }
            fn make_linear_gradient(
                &mut self,
                sx: f32,
                sy: f32,
                ex: f32,
                ey: f32,
                c: &[ColorInt],
                st: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_linear_gradient(sx, sy, ex, ey, c, st)
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                r: f32,
                c: &[ColorInt],
                st: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_radial_gradient(cx, cy, r, c, st)
            }
            fn make_render_path(
                &mut self,
                p: nux_render_api::RawPath,
                fr: nux_render_api::FillRule,
            ) -> Box<dyn RenderPath> {
                self.inner.make_render_path(p, fr)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                self.inner.make_render_paint()
            }
            fn decode_image(
                &mut self,
                b: &[u8],
            ) -> Result<Box<dyn RenderImage>, nux_render_api::ImageDecodeError> {
                self.inner.decode_image(b)
            }
        }

        let rstb = scene3d_pbr_shader_rstb();
        // Match the repository-embedded `scene3d_pbr.rstb` canonical SHA-256 digest
        // (`All` slice on macOS, `AppleMetal` slice on iOS) so `ContextMetal`
        // executes the genuine Apple Metal MSL path end-to-end.
        const SCENE3D_PBR_ALL_SHA256: [u8; 32] = [
            0x6a, 0xb0, 0x50, 0x34, 0xfd, 0xf0, 0x30, 0x07, 0xd9, 0xc9, 0x24, 0x49, 0xa9, 0xaf,
            0x2d, 0xa4, 0x1a, 0x71, 0x86, 0xca, 0x8a, 0xba, 0x22, 0xd3, 0xce, 0xdb, 0xcd, 0x95,
            0x4b, 0x13, 0x8c, 0x74,
        ];
        const SCENE3D_PBR_APPLE_METAL_SHA256: [u8; 32] = [
            0xbb, 0xf4, 0x32, 0x4f, 0xcf, 0xbd, 0x55, 0x19, 0x6c, 0x8b, 0x3a, 0x01, 0x5a, 0x4d,
            0x44, 0x2a, 0x06, 0x07, 0xb2, 0xc8, 0x83, 0x67, 0xd9, 0x4f, 0x9f, 0x6a, 0x6f, 0xa7,
            0x20, 0x59, 0xc8, 0xb0,
        ];
        #[allow(unsafe_code)]
        let provenance = unsafe {
            let digest = if cfg!(target_os = "ios")
                && !cfg!(any(
                    feature = "builtin-shaders-all",
                    feature = "builtin-shaders-wgsl",
                    feature = "builtin-shaders-spirv"
                )) {
                SCENE3D_PBR_APPLE_METAL_SHA256
            } else {
                SCENE3D_PBR_ALL_SHA256
            };
            GpuCanvasShaderProvenance::for_verified_artifact_digest_unchecked(
                rstb.len() as u64,
                digest,
            )
        };

        let mut tbl = Scene3dTable::new();
        tbl.sync_shader_asset(RegisteredShaderAsset {
            asset_id: 42,
            name: "moving_moon.wgsl".to_owned(),
            artifact_bytes: std::sync::Arc::from(rstb),
            provenance: Some(provenance.clone()),
            interface: ShaderInterface {
                hook_kind: ShaderHookKind::Material3d,
                geometry: ShaderGeometryKind::Quad,
                reads: ShaderReadFlags::default(),
                ubo_size: 0,
                fields: Vec::new(),
                textures: Vec::new(),
                passes: Vec::new(),
                material_flags: Material3dFlags {
                    alpha_mode: Material3dFlags::ALPHA_OPAQUE,
                    ..Material3dFlags::default()
                },
            },
        });

        let sid = tbl.alloc_scene3d(NodeIdx(1), None);
        {
            let mut w = tbl.entry(sid).unwrap().world.borrow_mut();
            // Slot 0: entity-bound `movingMoon` starting Opaque.
            w.materials.push(MaterialInstanceEntry {
                generation: 1,
                alive: true,
                shader_asset_id: 42,
                shader_ref: ScriptAssetRef::Id(42),
                uniform_values: SharedStringMap::new(),
                ubo_bytes: Vec::new(),
                alpha_mode_override: None,
                double_sided_override: None,
                image_bindings: SharedU64Map::new(),
                video_bindings: SharedU64Map::new(),
                shader_flags: Material3dFlags {
                    alpha_mode: Material3dFlags::ALPHA_OPAQUE,
                    ..Material3dFlags::default()
                },
                uses_time: false,
                supports_instancing: true,
            });
            w.alive.push(true);
            w.default_material.push(Some(Material3dHandle {
                slot: 0,
                generation: 1,
            }));
            w.slot_materials.push(SharedU64Map::new());
            w.named_slot_materials.push(SharedStringMap::new());

            // Slot 1: batch-bound instanced material starting Opaque with 0 active instances.
            w.materials.push(MaterialInstanceEntry {
                generation: 1,
                alive: true,
                shader_asset_id: 42,
                shader_ref: ScriptAssetRef::Id(42),
                uniform_values: SharedStringMap::new(),
                ubo_bytes: Vec::new(),
                alpha_mode_override: None,
                double_sided_override: None,
                image_bindings: SharedU64Map::new(),
                video_bindings: SharedU64Map::new(),
                shader_flags: Material3dFlags {
                    alpha_mode: Material3dFlags::ALPHA_OPAQUE,
                    ..Material3dFlags::default()
                },
                uses_time: false,
                supports_instancing: true,
            });
            w.batches.push(InstanceBatchEntry {
                generation: 1,
                alive: true,
                visible: false,
                cast_shadow: false,
                source: EntityGeometrySource::Empty,
                material: Some(Material3dHandle {
                    slot: 1,
                    generation: 1,
                }),
                max_count: 16,
                active_count: 0,
                data: Vec::new(),
                dirty: false,
                gpu_batch_id: 1,
                gpu_uploaded: false,
                revision: 1,
            });
        }

        let mut fac = LiveMetalFactory {
            inner: NullFactory,
            ore: Rc::clone(&ore_handle),
        };
        let target_samples = if metal_rc.borrow().features().maxSamples >= 4 {
            4u32
        } else {
            1u32
        };

        // 1. Startup off-thread prewarm runs before Frame 0.
        tbl.prewarm_registered_materials(&mut fac);
        metal_rc.borrow().wait_for_shader_prewarm_idle();
        let compiles_after_prewarm = metal_rc.borrow().pso_compile_count();
        assert_eq!(
            compiles_after_prewarm, 4,
            "background prewarm must compile exactly 4 PSOs: (Opaque, AlphaBlend) x (non-instanced, instanced)"
        );

        // 2. Frame-0 render compiles 0 synchronous PSOs (both non-instanced + instanced hit warm cache).
        let frame0_invalidated = tbl.gpu.prepare_custom_materials_for_samples(
            &mut fac,
            &[CustomMaterialPrepareSpec {
                asset_id: 42,
                artifact_bytes: rstb,
                provenance: Some(&provenance),
                required_variants: vec![
                    CustomMaterialVariantSpec {
                        blend_mode: Scene3dBlendMode::Opaque,
                        double_sided: false,
                        mirrored: false,
                        instanced: false,
                    },
                    CustomMaterialVariantSpec {
                        blend_mode: Scene3dBlendMode::Opaque,
                        double_sided: false,
                        mirrored: false,
                        instanced: true,
                    },
                ],
            }],
            target_samples,
        );
        assert!(!frame0_invalidated);
        assert_eq!(
            metal_rc.borrow().pso_compile_count(),
            compiles_after_prewarm,
            "Frame-0 Opaque non-instanced + instanced draws must incur 0 sync Metal PSO compiles"
        );

        // 3. Mid-animation `setAlphaMode("blend")` on BOTH entity (`movingMoon`)
        //    and instanced batch (`crown`/`splatter`), including double-sided and
        //    mirrored winding permutations, must incur 0 synchronous Metal PSO compiles!
        {
            let mut w = tbl.entry(sid).unwrap().world.borrow_mut();
            w.materials[0].alpha_mode_override = Some(Material3dFlags::ALPHA_BLEND);
            w.materials[1].alpha_mode_override = Some(Material3dFlags::ALPHA_BLEND);
        }
        tbl.prewarm_registered_materials(&mut fac);
        let mid_anim_invalidated = tbl.gpu.prepare_custom_materials_for_samples(
            &mut fac,
            &[CustomMaterialPrepareSpec {
                asset_id: 42,
                artifact_bytes: rstb,
                provenance: Some(&provenance),
                required_variants: vec![
                    CustomMaterialVariantSpec {
                        blend_mode: Scene3dBlendMode::AlphaBlend,
                        double_sided: false,
                        mirrored: false,
                        instanced: false,
                    },
                    CustomMaterialVariantSpec {
                        blend_mode: Scene3dBlendMode::AlphaBlend,
                        double_sided: true,
                        mirrored: true,
                        instanced: false,
                    },
                    CustomMaterialVariantSpec {
                        blend_mode: Scene3dBlendMode::AlphaBlend,
                        double_sided: false,
                        mirrored: false,
                        instanced: true,
                    },
                    CustomMaterialVariantSpec {
                        blend_mode: Scene3dBlendMode::AlphaBlend,
                        double_sided: true,
                        mirrored: true,
                        instanced: true,
                    },
                ],
            }],
            target_samples,
        );
        assert!(!mid_anim_invalidated);
        assert_eq!(
            metal_rc.borrow().pso_compile_count(),
            compiles_after_prewarm,
            "mid-animation setAlphaMode(\"blend\") must hit warm Metal PSO cache with 0 sync compiles"
        );
    }
}
