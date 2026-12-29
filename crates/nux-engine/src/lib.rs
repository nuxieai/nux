//! `nux-engine`: Flat-table command-tree runtime core.
//!
//! Single-source-of-truth SoA tables with generational 32-bit node handles,
//! O(1) tree splices, zero-alloc streaming `NXCB` command decoding, and zero
//! dependency on `mechanical_port`.

#![deny(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::unwrap_in_result
    )
)]

mod compact_map;
#[doc(hidden)]
pub use nux_render_api::compact_hash_map;
#[doc(hidden)]
pub use nux_render_api::compact_sort;
pub mod audio;
pub mod draw_order;
pub mod filter;
pub mod flight;
pub mod haptic;
pub mod id;
pub mod input;
pub mod layout;
pub mod media;
pub mod model3d;
pub mod motion;
pub mod nxcb;
pub mod player;
pub mod rig;
pub mod scene;
pub mod scene3d;
pub(crate) mod schema_table;
pub mod script;
pub mod scroll;
pub mod semantics;
pub mod shader;
pub mod shape;
pub mod target_pool;
pub mod text;
pub mod transform;
pub mod tree;
pub mod video;

pub use audio::{ExternalAudioProcessorHost, NoopAudioProcessorHost};
#[cfg(feature = "scripting-luau")]
pub use audio::{ExternalAudioProcessorInstaller, Scene3dAudioScope};
pub use draw_order::{
    BackdropRootDrawError, ClipEntry, DrawOp, DrawOrder, DrawStats, ExternalBackdropRoot,
    InterleavedDrawOp, MAX_BACKDROP_NESTING_DEPTH, MAX_BACKDROP_SPLITS_PER_FRAME,
    ScreenTargetContext,
};
pub use filter::{
    BoxFilterEntry, FilterTable, PROP_BACKDROP_BLUR, PROP_BACKDROP_BRIGHTNESS,
    PROP_BACKDROP_CONTRAST, PROP_BACKDROP_SATURATE, PROP_FILTER_BLUR, PROP_FILTER_BRIGHTNESS,
    PROP_FILTER_CONTRAST, PROP_FILTER_DROP_SHADOW_BLUR, PROP_FILTER_DROP_SHADOW_COLOR,
    PROP_FILTER_DROP_SHADOW_OFFSET_X, PROP_FILTER_DROP_SHADOW_OFFSET_Y, PROP_FILTER_GRAYSCALE,
    PROP_FILTER_HUE_ROTATE, PROP_FILTER_INVERT, PROP_FILTER_SATURATE, PROP_FILTER_SEPIA,
    TYPE_BOX_FILTER,
};
pub use flight::{
    FlightRenderOverride, FlightShadowOverride, FlightTable, LiveFlightRecord, LiveStepRecord,
    FlightPose, LiveStepUnitRecord, ResolvedSurfaceFlight, WorldRect,
};
pub use haptic::{
    EngineHapticCommand, EngineHapticCommandKind, EngineHapticPulse, HAPTIC_PRESET_NAMES,
    HapticQueue, MAX_ENGINE_HAPTIC_PLAYS_PER_STEP, MAX_HAPTIC_DURATION_MS, MAX_SCRIPT_HAPTIC_AT_MS,
    MAX_SCRIPT_HAPTIC_PULSES_PER_CALL, MIN_HAPTIC_DURATION_MS, NestedHapticEvent,
    ScriptHapticPulse, ScriptHapticRequest, canonical_haptic_preset, normalize_script_pulses,
    preset_total_duration_ms, push_coalesced_script_haptic,
};
pub use id::{
    BoneId, BoxId, CommandId, ConstraintId, DragId, FilterId, ImageId, Model3dId, NodeId, NodeIdx,
    ObjectRef, PaintId, PathId, Scene3dId, ScriptId, ScrollId, SemanticId, ShaderId, ShapeId,
    SkinId, StackingCtxId, TendonId, TextId, TextInputId, TextRunId, TextStyleId, VertexId,
    VideoId,
};
pub use input::{InputTable, PointerOutcome, PressedLook, TextInputEntry};
pub use layout::{CursorStyle, LayoutRect, LayoutSolveStats, LayoutTable, LeavingLayoutState};
pub use media::{ImageFit, MediaTable};
pub use model3d::{
    BakedModel3d, DecodedTextureImage, Model3dAdvanceStats, Model3dEntry, Model3dEnvironmentPreset,
    Model3dTable, Model3dToneMapping, RegisteredModel3dAsset,
};
pub use motion::{
    ActiveStateMachineState, FOLLOW_AXIS_PRESENTATION, FOLLOW_AXIS_PRESENTATION_COVER,
    InterpolatorDef, LoopMode, MotionAdvanceStats, MotionPart, MotionTable, MotionValue,
    PROP_KEYFRAME_HAPTIC_DURATION_MS, PROP_KEYFRAME_HAPTIC_INTENSITY,
    PROP_PRESENTATION_COVER_PROGRESS, PROP_PRESENTATION_FADE_FACTOR, PROP_PRESENTATION_PROGRESS,
    PropertyTransitionSpec,
    PropertyWrite, SPRING_MAX_SETTLE_S, SmInputError, SpringTransition, StateChangeReport,
    TYPE_KEYFRAME_HAPTIC, TransitionValue, spring_eval_ivp, spring_ivp_rest_time,
    spring_params_from_bounce, spring_params_from_physics,
};
pub use nux_kernels::text::font_hb::HbFont;
pub use nux_render_api::GpuCanvasShaderProvenance;
pub use nxcb::{
    BorrowedValue, CommandIter, CommandRecord, CommandStream, DecodeError, DecodeProblem,
    NxcbBuilder, ObjectRefSlice, SCHEMA_DIGEST, SurfaceFlightRef, SurfaceFlightSlice, TargetSlice,
};
pub use player::{
    EngineArtboardDef, EngineDriver, EngineDriverRound, EngineFile, EngineFocusInput,
    EngineInputChange, EngineMotionMeta, EngineOrderedReport, EnginePlayer, EnginePlayerEvent,
    EnginePointerEvent, EngineStepInput, EngineStepOutput, EngineWriter, MAX_DRIVER_ROUNDS,
    POINTER_MOD_ALT, POINTER_MOD_CTRL, POINTER_MOD_META, POINTER_MOD_SHIFT, PlayerError,
};
pub use rig::{
    BoneEntry, ConstraintEntry, ConstraintKind, RigSolveStats, RigTable, SkinEntry, TendonEntry,
    WeightEntry, deform_point_with_matrices,
};
pub use scene::{
    AdvanceStats, ApplyError, BatchError, BatchProblem, BatchReceipt, DriverPropertyKind,
    ElementBoundsEntry, EngineClipLayer, EngineIslandError, EngineIslandFrame, EngineLiveTextInput,
    EnginePressKind, EngineScrollRegion, EngineTextEdit, EngineTextEditKind, EngineTextFieldError,
    EngineTextFieldLook, EngineTextGeometryError, EngineTextInputGeometry, EngineTextInputRect,
    EngineTextInputState, EngineTextRunGeometry, EngineVisibleVideo, FrameDrawStats,
    OwnedPropertyValue, PressReport, Scene, StepReport, default_property_value,
};
pub use scene3d::{
    Scene3dAdvanceStats, Scene3dAudioCommand, Scene3dEntry, Scene3dReduceMotionPolicy,
    Scene3dScriptModuleSummary, Scene3dShadowMode, Scene3dTable, ScriptEventPayload,
    ScriptEventReport,
};
pub use script::{
    DEFAULT_SCRIPT_STEP_BUDGET, ExternalScriptBackend, ExternalScriptInstance, ScriptAdvanceStats,
    ScriptArtboardTemplate, ScriptAssetRef, ScriptEntry, ScriptError, ScriptInputValue,
    ScriptPointerPhase, ScriptProtocol, ScriptTable,
};
pub use scroll::{
    ANDROID_CONTENT_OFFSET_ANIM_DURATION_S, ANDROID_DECELERATION_RATE, ANDROID_EDGE_DAMPING_RATIO,
    ANDROID_EDGE_EXP_DIST, ANDROID_EDGE_EXP_STRETCH, ANDROID_EDGE_LINEAR_DIST_TAKEOVER_PX,
    ANDROID_EDGE_LINEAR_STRETCH, ANDROID_EDGE_LINEAR_VEL_TAKEOVER_PX_S, ANDROID_EDGE_NATURAL_FREQ,
    ANDROID_EDGE_ON_ABSORB_VEL_ADJ, ANDROID_EDGE_VAL_THRESHOLD, ANDROID_EDGE_VEL_THRESHOLD,
    ANDROID_FLING_DESTRETCH_FACTOR, ANDROID_MAX_FLING_VELOCITY_DP_S,
    ANDROID_MIN_FLING_VELOCITY_DP_S, ANDROID_PHYSICAL_COEFF_DP, ANDROID_SCROLL_FRICTION,
    ANDROID_SPLINE_END_TENSION, ANDROID_SPLINE_INFLEXION, ANDROID_SPLINE_P1, ANDROID_SPLINE_P2,
    ANDROID_SPLINE_START_TENSION, ANDROID_TOUCH_SLOP_DP, ANDROID_VISCOUS_FLUID_SCALE,
    ANDROID_VT_ASSUME_STOPPED_S, ANDROID_VT_HISTORY_SIZE, ANDROID_VT_HORIZON_S,
    DEFAULT_EDGE_POP_INSET, DEFAULT_THROW_CROSS_AXIS, DragAnim, DragEntry, DragMode,
    IOS_BOUNCE_DECAY_RATE, IOS_BOUNCE_SETTLE_BAND_PT,
    IOS_CAN_SCROLL_EPSILON, IOS_CONTENT_OFFSET_ANIM_DURATION_S, IOS_DECEL_STOP_SPEED_PT_PER_MS_SQ,
    IOS_DECELERATION_RATE_FAST, IOS_DECELERATION_RATE_NORMAL, IOS_FAST_FLICK_CHAIN_WINDOW_S,
    IOS_FAST_FLICK_MAX_MULTIPLIER, IOS_RELEASE_MIN_SPEED_PT_PER_MS_SQ, IOS_RUBBER_BAND_COEFF_TOUCH,
    IOS_SINGLE_AXIS_ANGLE_TAN, ImpulseVelocityTracker, LIFT_STILL_S, PROP_DRAG_SOURCE_CROSS_AXIS,
    PROP_DRAG_SOURCE_MODE, PROP_DRAG_SOURCE_THRESHOLD, PROP_SCROLL_SNAP_ALIGN,
    PROP_SCROLL_SNAP_MODE, PROP_SCROLL_TARGET_INDEX, PROP_SCROLL_TO, PROP_TRANSITION_DRAG_MODE,
    PROP_TRANSITION_DRAG_TRAVEL, PresentationDragPhase, PresentationDragReport,
    SNAP_PAGE_FLICK_MIN_VEL_PTS_S, SWIPE_FLING_MIN_VELOCITY_PT_S, SWIPE_FLING_PROJECTION_S,
    SWIPE_PAST_RESISTANCE, SWIPE_PULLBACK_CANCEL_VELOCITY_PT_S, SWIPE_THRESHOLD_POINTS,
    ScrollAdvanceStats, ScrollDirection, ScrollEntry, ScrollPhysicsKind, ScrollPlatform,
    ScrollSnapAlign, ScrollSnapMode, ScrollSnapReport, ScrollTable, SnapSpring, SwipeDirection,
    SwipeReport, TransitionDragConfig, TransitionDragMode, VelocityEstimator,
    android_damp_stretch_vector, android_spline_fling_distance, android_spline_fling_duration_s,
    android_viscous_fluid_curve, held_displacement, held_displacement_with_threshold,
    inverse_rubber_band, invert_held_displacement_with_threshold, ios_content_offset_curve,
    ios_exp_decay, round_px, rubber_band, rubberband_displacement, snap_ios_deceleration_rate,
    swipe_displacement,
};
pub use semantics::{SemanticEntry, SemanticNodeSnapshot, SemanticsTable};
pub use shader::{
    RegisteredShaderAsset, ShaderAdvanceStats, ShaderEntry, ShaderInputSlot, ShaderInputSlotValue,
    ShaderNodeRole, ShaderPassEntry, ShaderTable,
};
pub use shape::{
    DashSpec, FeatherSpec, GradientSpec, PaintKind, PaintOwner, PathKind, ShapeRebuildStats,
    ShapeTable, TrimSpec, VertexKind,
};
pub use text::{TextRebuildStats, TextTable};
pub use transform::TransformTable;
pub use tree::{ChildIter, DirtyBits, NodeFlags, NodeKind, TreeTable};
pub use video::{
    EngineCaptionCue, EngineVideoEvent, EngineVideoMediaEvent, ScriptVideoBridge,
    ScriptVideoCommand, VideoAdvanceStats, VideoAssetEntry, VideoDecoderAction, VideoEntry,
    VideoPlaybackState, VideoTable,
};
