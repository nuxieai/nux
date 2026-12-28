//! Natively-flat SoA motion engine (`MotionTable`):
//! - `LinearAnimation` (OneShot, Loop, PingPong, work area, quantize)
//! - Keyframe interpolators (`Hold`, `Linear`, `CubicEase`, `CubicValue`,
//!   `Elastic`, and 64-bit damped harmonic `Spring` in duration & physics forms)
//! - `AnimationFollow` (scroll/drag position-driven scrubbing)
//! - `StateMachine` (bool/number/trigger inputs, layers, entry/any/exit/animation
//!   states, transitions, conditions, cross-fade blending)
//! - Exits (`Drop { element, exit }` -> `NodeFlags::LEAVING` until exit completes)
//!
//! Single source of truth: zero `CoreHandle`, zero `RefCell`, zero `ImportStack`,
//! zero per-frame heap allocations during `advance`.

use crate::compact_map::CompactU64HashMap;
use std::ops::Range;

use nux_kernels::css_layout::keys as css_keys;
use nux_render_api::ColorInt;

use crate::haptic::{HapticQueue, is_haptic_owner_visible};
use crate::id::{CommandId, NodeIdx};
use crate::nxcb::BorrowedValue;
use crate::scene::PROP_DRAWABLE_FLAGS;
use crate::tree::{NodeFlags, NodeKind, TreeTable};

/// Schema type keys for animations, interpolators, and state machines.
pub const TYPE_KEYED_OBJECT: u16 = 25;
pub const TYPE_KEYED_PROPERTY: u16 = 26;
pub const TYPE_CUBIC_EASE_INTERPOLATOR: u16 = 28;
pub const TYPE_KEYFRAME_DOUBLE: u16 = 30;
pub const TYPE_LINEAR_ANIMATION: u16 = 31;
pub const TYPE_KEYFRAME_COLOR: u16 = 37;
pub const TYPE_KEYFRAME_ID: u16 = 50;
pub const TYPE_STATE_MACHINE: u16 = 53;
pub const TYPE_STATE_MACHINE_NUMBER: u16 = 56;
pub const TYPE_STATE_MACHINE_LAYER: u16 = 57;
pub const TYPE_STATE_MACHINE_TRIGGER: u16 = 58;
pub const TYPE_STATE_MACHINE_BOOL: u16 = 59;
pub const TYPE_ANIMATION_STATE: u16 = 61;
pub const TYPE_ANY_STATE: u16 = 62;
pub const TYPE_ENTRY_STATE: u16 = 63;
pub const TYPE_EXIT_STATE: u16 = 64;
pub const TYPE_STATE_TRANSITION: u16 = 65;
pub const TYPE_TRANSITION_TRIGGER_CONDITION: u16 = 68;
pub const TYPE_TRANSITION_NUMBER_CONDITION: u16 = 70;
pub const TYPE_TRANSITION_BOOL_CONDITION: u16 = 71;
pub const TYPE_BLEND_STATE_DIRECT: u16 = 73;
pub const TYPE_BLEND_ANIMATION_1D: u16 = 75;
pub const TYPE_BLEND_STATE_1D_INPUT: u16 = 76;
pub const TYPE_BLEND_ANIMATION_DIRECT: u16 = 77;
pub const TYPE_BLEND_STATE_TRANSITION: u16 = 78;
pub const TYPE_KEYFRAME_BOOL: u16 = 84;
pub const TYPE_EVENT: u16 = 128;
pub const TYPE_CUBIC_VALUE_INTERPOLATOR: u16 = 138;
pub const TYPE_CUBIC_INTERPOLATOR: u16 = 139;
pub const TYPE_STATE_MACHINE_FIRE_EVENT: u16 = 169;
pub const TYPE_KEYFRAME_CALLBACK: u16 = 171;
pub const TYPE_ELASTIC_INTERPOLATOR: u16 = 174;
pub const TYPE_KEYFRAME_UINT: u16 = 450;
pub const TYPE_SPRING_INTERPOLATOR: u16 = 60004;
pub const TYPE_PROPERTY_TRANSITION: u16 = 60005;
pub const TYPE_ANIMATION_FOLLOW: u16 = 60006;
pub const TYPE_KEYFRAME_HAPTIC: u16 = 60010;

pub const PROP_PROP_TRANSITION_KEY: u16 = 60033;
pub const PROP_PROP_TRANSITION_DURATION: u16 = 60034;
pub const PROP_PROP_TRANSITION_DELAY: u16 = 60035;
pub const PROP_PROP_TRANSITION_INTERP_ID: u16 = 60036;
pub const PROP_PROP_TRANSITION_REDUCIBLE: u16 = 60037;
pub const PROP_PROP_TRANSITION_END_EVENT: u16 = 60051;
pub const PROP_SM_LAYER_BLEND_MODE: u16 = 60052;
/// Follow axis selector for route presentation progress (`0` = Y, `1` = X, `2` = Presentation, `3` = PresentationCover).
pub const FOLLOW_AXIS_PRESENTATION: u8 = 2;
/// Follow axis selector for covered-route presentation progress (`0.0` uncovered -> `1.0` fully covered).
pub const FOLLOW_AXIS_PRESENTATION_COVER: u8 = 3;
/// Per-node presentation progress property (`0.0` away -> `1.0` resting on top),
/// sampled by `AnimationFollow` bindings with `FOLLOW_AXIS_PRESENTATION`.
pub const PROP_PRESENTATION_PROGRESS: u16 = 62050;
/// Per-node covered-route presentation progress property (`0.0` uncovered -> `1.0` covered),
/// sampled by `AnimationFollow` bindings with `FOLLOW_AXIS_PRESENTATION_COVER` (UNIV-8924).
pub const PROP_PRESENTATION_COVER_PROGRESS: u16 = 62053;
/// Per-node route presentation fade multiplier (`0.0..=1.0`, default `1.0`),
/// composed multiplicatively with `PROP_OPACITY` so a route's own fade never
/// fights a `FOLLOW_AXIS_PRESENTATION_COVER` animation keying root opacity (UNIV-8924).
pub const PROP_PRESENTATION_FADE_FACTOR: u16 = 62054;
pub const PROP_SM_LAYER_MIX_VALUE: u16 = 60053;
pub const PROP_SM_LAYER_MIX_INPUT_ID: u16 = 60054;
pub const PROP_KEYFRAME_HAPTIC_DURATION_MS: u16 = 60055;
pub const PROP_KEYFRAME_HAPTIC_INTENSITY: u16 = 60056;
pub const PROP_TRANSITION_IS_HOLD: u16 = 60023;

pub const TRANSFORM_CHAN_X: u8 = 1 << 0;
pub const TRANSFORM_CHAN_Y: u8 = 1 << 1;
pub const TRANSFORM_CHAN_ROTATION: u8 = 1 << 2;
pub const TRANSFORM_CHAN_SCALE_X: u8 = 1 << 3;
pub const TRANSFORM_CHAN_SCALE_Y: u8 = 1 << 4;

#[inline]
fn transform_channel_bit(property_key: u16) -> u8 {
    match property_key {
        crate::scene::PROP_NODE_X | crate::scene::PROP_NODE_X_ALT => TRANSFORM_CHAN_X,
        crate::scene::PROP_NODE_Y | crate::scene::PROP_NODE_Y_ALT => TRANSFORM_CHAN_Y,
        crate::scene::PROP_ROTATION => TRANSFORM_CHAN_ROTATION,
        crate::scene::PROP_SCALE_X => TRANSFORM_CHAN_SCALE_X,
        crate::scene::PROP_SCALE_Y => TRANSFORM_CHAN_SCALE_Y,
        _ => 0,
    }
}

/// Schema property keys for animations & keyframes.
pub const PROP_KEYED_OBJECT_ID: u16 = 51;
pub const PROP_KEYED_PROPERTY_KEY: u16 = 53;
pub const PROP_ANIM_NAME: u16 = 55;
pub const PROP_ANIM_FPS: u16 = 56;
pub const PROP_ANIM_DURATION: u16 = 57;
pub const PROP_ANIM_SPEED: u16 = 58;
pub const PROP_ANIM_LOOP: u16 = 59;
pub const PROP_ANIM_WORK_START: u16 = 60;
pub const PROP_ANIM_WORK_END: u16 = 61;
pub const PROP_ANIM_ENABLE_WORK_AREA: u16 = 62;
pub const PROP_ANIM_QUANTIZE: u16 = 376;

pub const PROP_CUBIC_X1: u16 = 63;
pub const PROP_CUBIC_Y1: u16 = 64;
pub const PROP_CUBIC_X2: u16 = 65;
pub const PROP_CUBIC_Y2: u16 = 66;

pub const PROP_KEYFRAME_FRAME: u16 = 67;
pub const PROP_KEYFRAME_INTERP_TYPE: u16 = 68;
pub const PROP_KEYFRAME_INTERP_ID: u16 = 69;
pub const PROP_KEYFRAME_DOUBLE_VALUE: u16 = 70;
pub const PROP_KEYFRAME_COLOR_VALUE: u16 = 88;
pub const PROP_KEYFRAME_ID_VALUE: u16 = 122;
pub const PROP_KEYFRAME_BOOL_VALUE: u16 = 181;
pub const PROP_KEYFRAME_UINT_VALUE: u16 = 631;
pub const PROP_EVENT_NAME: u16 = 4;
pub const PROP_FIRE_EVENT_ID: u16 = 392;
pub const PROP_FIRE_EVENT_OCCURS: u16 = 393;
pub const PROP_EVENT_TRIGGER: u16 = 395;

pub const PROP_ELASTIC_EASING: u16 = 405;
pub const PROP_ELASTIC_AMPLITUDE: u16 = 406;
pub const PROP_ELASTIC_PERIOD: u16 = 407;

pub const PROP_SPRING_BOUNCE: u16 = 60029;
pub const PROP_SPRING_STIFFNESS: u16 = 60030;
pub const PROP_SPRING_DAMPING: u16 = 60031;
pub const PROP_SPRING_MASS: u16 = 60032;

pub const PROP_FOLLOW_AXIS: u16 = 60040;
pub const PROP_FOLLOW_RANGE_UNIT: u16 = 60041;
pub const PROP_FOLLOW_RANGE_START: u16 = 60042;
pub const PROP_FOLLOW_RANGE_END: u16 = 60043;

/// Schema property keys for state machines.
pub const PROP_SM_COMPONENT_NAME: u16 = 138;
pub const PROP_SM_NUMBER_VALUE: u16 = 140;
pub const PROP_SM_BOOL_VALUE: u16 = 141;
pub const PROP_ANIM_STATE_ANIMATION_ID: u16 = 149;
pub const PROP_TRANSITION_STATE_TO_ID: u16 = 151;
pub const PROP_TRANSITION_FLAGS: u16 = 152;
pub const PROP_TRANSITION_DURATION: u16 = 158;
pub const PROP_TRANSITION_EXIT_TIME: u16 = 160;
pub const PROP_TRANSITION_INTERP_TYPE: u16 = 349;
pub const PROP_TRANSITION_INTERP_ID: u16 = 350;
pub const PROP_CONDITION_INPUT_ID: u16 = 155;
pub const PROP_CONDITION_OP: u16 = 156;
pub const PROP_CONDITION_NUMBER_VALUE: u16 = 157;
pub const PROP_BLEND_ANIM_ANIMATION_ID: u16 = 165;
pub const PROP_BLEND_ANIM_1D_VALUE: u16 = 166;
pub const PROP_BLEND_STATE_1D_INPUT_ID: u16 = 167;
pub const PROP_BLEND_ANIM_DIRECT_INPUT_ID: u16 = 168;
pub const PROP_ADVANCEABLE_STATE_SPEED: u16 = 292;
pub const PROP_BLEND_ANIM_DIRECT_MIX_VALUE: u16 = 297;
pub const PROP_BLEND_ANIM_DIRECT_SOURCE: u16 = 298;
pub const PROP_LAYER_STATE_FLAGS: u16 = 536;
pub const PROP_STATE_TRANSITION_RANDOM_WEIGHT: u16 = 537;

/// LayerState flags matching upstream Rive (`LayerStateFlags`).
pub const STATE_FLAG_RANDOM: u32 = 1 << 0;
pub const STATE_FLAG_RESET: u32 = 1 << 1;

/// StateTransition flags matching upstream Rive (`StateTransitionFlags`).
const TRANSITION_FLAG_DISABLED: u32 = 1 << 0;
const TRANSITION_FLAG_DURATION_IS_PERCENTAGE: u32 = 1 << 1;
const TRANSITION_FLAG_ENABLE_EXIT_TIME: u32 = 1 << 2;
const TRANSITION_FLAG_EXIT_TIME_IS_PERCENTAGE: u32 = 1 << 3;

/// Classification of parentless `Create` definition parts handled by [`MotionTable`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionPart {
    Animation,
    KeyedObject,
    KeyedProperty,
    KeyFrameDouble,
    KeyFrameColor,
    KeyFrameBool,
    KeyFrameId,
    KeyFrameUint,
    KeyFrameCallback,
    KeyFrameHaptic,
    Event,
    FireEvent,
    CubicEase,
    CubicValue,
    Elastic,
    Spring,
    Follow,
    StateMachine,
    SmBool,
    SmNumber,
    SmTrigger,
    SmLayer,
    AnimState,
    AnyState,
    EntryState,
    ExitState,
    BlendState1D,
    BlendAnim1D,
    BlendStateDirect,
    BlendAnimDirect,
    Transition,
    CondBool,
    CondNumber,
    CondTrigger,
}

impl MotionPart {
    pub fn from_type_key(kind: u16) -> Option<Self> {
        match kind {
            TYPE_LINEAR_ANIMATION => Some(Self::Animation),
            TYPE_KEYED_OBJECT => Some(Self::KeyedObject),
            TYPE_KEYED_PROPERTY => Some(Self::KeyedProperty),
            TYPE_KEYFRAME_DOUBLE => Some(Self::KeyFrameDouble),
            TYPE_KEYFRAME_COLOR => Some(Self::KeyFrameColor),
            TYPE_KEYFRAME_BOOL => Some(Self::KeyFrameBool),
            TYPE_KEYFRAME_ID => Some(Self::KeyFrameId),
            TYPE_KEYFRAME_UINT => Some(Self::KeyFrameUint),
            TYPE_KEYFRAME_CALLBACK => Some(Self::KeyFrameCallback),
            TYPE_KEYFRAME_HAPTIC => Some(Self::KeyFrameHaptic),
            TYPE_EVENT => Some(Self::Event),
            TYPE_STATE_MACHINE_FIRE_EVENT => Some(Self::FireEvent),
            TYPE_CUBIC_EASE_INTERPOLATOR | TYPE_CUBIC_INTERPOLATOR => Some(Self::CubicEase),
            TYPE_CUBIC_VALUE_INTERPOLATOR => Some(Self::CubicValue),
            TYPE_ELASTIC_INTERPOLATOR => Some(Self::Elastic),
            TYPE_SPRING_INTERPOLATOR => Some(Self::Spring),
            TYPE_ANIMATION_FOLLOW => Some(Self::Follow),
            TYPE_STATE_MACHINE => Some(Self::StateMachine),
            TYPE_STATE_MACHINE_BOOL => Some(Self::SmBool),
            TYPE_STATE_MACHINE_NUMBER => Some(Self::SmNumber),
            TYPE_STATE_MACHINE_TRIGGER => Some(Self::SmTrigger),
            TYPE_STATE_MACHINE_LAYER => Some(Self::SmLayer),
            TYPE_ANIMATION_STATE => Some(Self::AnimState),
            TYPE_ANY_STATE => Some(Self::AnyState),
            TYPE_ENTRY_STATE => Some(Self::EntryState),
            TYPE_EXIT_STATE => Some(Self::ExitState),
            TYPE_BLEND_STATE_1D_INPUT => Some(Self::BlendState1D),
            TYPE_BLEND_ANIMATION_1D => Some(Self::BlendAnim1D),
            TYPE_BLEND_STATE_DIRECT => Some(Self::BlendStateDirect),
            TYPE_BLEND_ANIMATION_DIRECT => Some(Self::BlendAnimDirect),
            TYPE_STATE_TRANSITION | TYPE_BLEND_STATE_TRANSITION => Some(Self::Transition),
            TYPE_TRANSITION_BOOL_CONDITION => Some(Self::CondBool),
            TYPE_TRANSITION_NUMBER_CONDITION => Some(Self::CondNumber),
            TYPE_TRANSITION_TRIGGER_CONDITION => Some(Self::CondTrigger),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum LoopMode {
    OneShot = 0,
    Loop = 1,
    PingPong = 2,
}

impl LoopMode {
    fn from_u32(v: u32) -> Self {
        match v {
            1 => Self::Loop,
            2 => Self::PingPong,
            _ => Self::OneShot,
        }
    }
}

/// Scalar property value emitted by [`MotionTable::advance`] into `Scene`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MotionValue {
    Number(f32),
    Color(ColorInt),
    Bool(bool),
    Unsigned(u32),
}

/// One resolved property write emitted during `MotionTable::advance`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PropertyWrite {
    pub target: NodeIdx,
    pub property: u16,
    pub value: MotionValue,
}

/// State transition emitted when a `StateMachine` layer changes active state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StateChangeReport {
    pub motion_id: CommandId,
    pub layer_index: usize,
    pub state_index: usize,
}

/// Snapshot of a currently active `StateMachine` layer state for live editor readback.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveStateMachineState {
    pub motion_id: CommandId,
    pub machine_name: String,
    pub layer_index: usize,
    pub layer_name: String,
    pub state_index: usize,
    /// 0-based ordinal among authored non-fixed states (`Animation` / `Blend1D` / `BlendDirect`)
    /// within the layer, or `None` when in `Entry` / `Any` / `Exit`.
    pub authored_state_index: Option<usize>,
}

/// Statistics returned by [`MotionTable::advance`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MotionAdvanceStats {
    pub active_motions: usize,
    pub writes_emitted: usize,
    pub exits_completed: usize,
    pub owes_time: bool,
}

/// Flat interpolator definition.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum InterpolatorDef {
    CubicEase {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
    },
    CubicValue {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
    },
    Elastic {
        easing: u8,
        amplitude: f32,
        period: f32,
    },
    Spring {
        bounce: f32,
        stiffness: f32,
        damping: f32,
        mass: f32,
    },
}

impl InterpolatorDef {
    /// Evaluate easing progress for normalized `factor` in `[0, 1]` and segment `duration_sec`.
    pub fn evaluate(self, factor: f32, duration_sec: f32) -> f32 {
        match self {
            Self::CubicEase { x1, y1, x2, y2 } | Self::CubicValue { x1, y1, x2, y2 } => {
                cubic_bezier_ease(x1, y1, x2, y2, factor)
            }
            Self::Elastic {
                easing,
                amplitude,
                period,
            } => elastic_ease(easing, amplitude, period, factor),
            Self::Spring {
                bounce,
                stiffness,
                damping,
                mass,
            } => spring_evaluate(bounce, stiffness, damping, mass, factor, duration_sec),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TrackKind {
    Number,
    Color,
    Bool,
    Unsigned,
    Callback,
    Haptic,
}

#[derive(Clone, Copy, Debug)]
struct RawKeyFrame {
    frame: u32,
    interp_type: u8,
    interp_id: u32,
    f32_val: f32,
    u32_val: u32,
    bool_val: bool,
    haptic_duration_ms: u32,
    haptic_intensity: f32,
}

struct KeyedPropertyBuild {
    property_key: u16,
    kind: TrackKind,
    raw_frames: Vec<RawKeyFrame>,
}

struct KeyedObjectBuild {
    slot: u32,
    properties: Vec<usize>,
}

#[derive(Clone, Debug)]
struct TrackDef {
    slot: u32,
    property_key: u16,
    kind: TrackKind,
    range: Range<u32>,
}

#[derive(Clone, Copy, Debug)]
pub struct FollowDef {
    pub axis: u8,
    pub range_unit: u8,
    pub range_start: f32,
    pub range_end: f32,
}

impl Default for FollowDef {
    fn default() -> Self {
        Self {
            axis: 0,
            range_unit: 0,
            range_start: 0.0,
            range_end: 1.0,
        }
    }
}

struct AnimationDef {
    fps: u32,
    duration: u32,
    speed: f32,
    loop_mode: LoopMode,
    work_start: u32,
    work_end: u32,
    enable_work_area: bool,
    quantize: bool,
    keyed_objects: Vec<usize>,
    follow: Option<FollowDef>,
    compiled: bool,
    has_haptic_tracks: bool,
    has_visibility_tracks: bool,
    tracks: Vec<TrackDef>,
    /// Contiguous SoA keyframe slabs shared across all tracks in this animation.
    kf_frames: Vec<u32>,
    kf_interp_type: Vec<u8>,
    kf_interp_id: Vec<u32>,
    kf_f32: Vec<f32>,
    kf_u32: Vec<u32>,
    kf_bool: Vec<bool>,
    kf_haptic_duration_ms: Vec<u32>,
    kf_haptic_intensity: Vec<f32>,
}

impl AnimationDef {
    fn new() -> Self {
        Self {
            fps: 60,
            duration: 60,
            speed: 1.0,
            loop_mode: LoopMode::OneShot,
            work_start: 0,
            work_end: 0,
            enable_work_area: false,
            quantize: false,
            keyed_objects: Vec::new(),
            follow: None,
            compiled: false,
            has_haptic_tracks: false,
            has_visibility_tracks: false,
            tracks: Vec::new(),
            kf_frames: Vec::new(),
            kf_interp_type: Vec::new(),
            kf_interp_id: Vec::new(),
            kf_f32: Vec::new(),
            kf_u32: Vec::new(),
            kf_bool: Vec::new(),
            kf_haptic_duration_ms: Vec::new(),
            kf_haptic_intensity: Vec::new(),
        }
    }

    fn start_seconds(&self) -> f32 {
        let fps = self.fps.max(1) as f32;
        if self.enable_work_area {
            self.work_start as f32 / fps
        } else {
            0.0
        }
    }

    fn end_seconds(&self) -> f32 {
        let fps = self.fps.max(1) as f32;
        if self.enable_work_area {
            self.work_end.max(self.work_start) as f32 / fps
        } else {
            self.duration as f32 / fps
        }
    }

    fn duration_seconds(&self) -> f32 {
        (self.end_seconds() - self.start_seconds()).max(0.0)
    }

    /// Seconds a state playing this at `speed` has left from `time`, or `None`
    /// when it loops and so never ends.
    fn seconds_left(&self, time: f32, speed: f32) -> Option<f32> {
        if speed == 0.0 {
            return Some(0.0);
        }
        match self.loop_mode {
            LoopMode::Loop | LoopMode::PingPong => {
                (self.duration_seconds() <= 0.0).then_some(0.0)
            }
            LoopMode::OneShot => {
                let left = if speed > 0.0 {
                    self.end_seconds() - time
                } else {
                    time - self.start_seconds()
                };
                Some(if left > 1e-5 { left / speed.abs() } else { 0.0 })
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SmInputKind {
    Bool(bool),
    Number(f32),
    Trigger,
}

#[derive(Clone, Debug)]
struct SmInputDef {
    cmd_id: CommandId,
    name: String,
    default: SmInputKind,
}

#[derive(Clone, Copy, Debug)]
struct BlendAnim1DDef {
    anim_cmd_id: CommandId,
    anim_idx: u32, // AnimationDef index (or u32::MAX if unset)
    value: f32,
}

#[derive(Clone, Copy, Debug)]
struct BlendAnimDirectDef {
    anim_cmd_id: CommandId,
    anim_idx: u32, // AnimationDef index (or u32::MAX if unset)
    input_cmd_id: CommandId,
    input_idx: Option<usize>,
    mix_value: f32, // default 100.0
    source: u8,     // 0 = input, 1 = mixValue
}

#[derive(Clone, Debug)]
enum SmStateKind {
    Entry,
    Any,
    Exit,
    Animation(u32), // AnimationDef index (or u32::MAX if unset)
    Blend1D {
        input_cmd_id: CommandId,
        input_idx: Option<usize>,
        anims: Vec<BlendAnim1DDef>,
    },
    BlendDirect {
        anims: Vec<BlendAnimDirectDef>,
    },
}

impl SmStateKind {
    #[inline]
    fn is_entry(&self) -> bool {
        matches!(self, Self::Entry)
    }

    #[inline]
    fn is_any(&self) -> bool {
        matches!(self, Self::Any)
    }

    #[inline]
    fn is_pose_state(&self) -> bool {
        matches!(
            self,
            Self::Animation(_) | Self::Blend1D { .. } | Self::BlendDirect { .. }
        )
    }
}

#[derive(Clone, Copy, Debug)]
struct SmConditionDef {
    input_cmd_id: CommandId,
    input_idx: Option<usize>,
    op: u8,
    rhs: f32,
}

#[derive(Clone, Debug)]
struct MotionEventDef {
    name: String,
}

#[derive(Clone, Copy, Debug)]
struct SmFireEventDef {
    event_cmd_id: CommandId,
    event_idx: Option<usize>,
    occurs: u8,
}

#[derive(Clone, Copy, Debug)]
enum SmFireOwner {
    State(usize),
    Transition(usize),
}

#[derive(Clone, Debug)]
struct SmTransitionDef {
    state_to_cmd_id: CommandId,
    state_to_idx: Option<usize>,
    flags: u32,
    duration_ms: u32,
    exit_time: u32,
    interp_type: u8,
    interp_id: u32,
    is_hold: bool,
    random_weight: u32,
    conditions: Vec<usize>,
    fire_events: Vec<usize>,
}

#[derive(Clone, Debug)]
struct SmStateDef {
    cmd_id: CommandId,
    kind: SmStateKind,
    speed: f32,
    flags: u32,
    transitions: Vec<usize>,
    fire_events: Vec<usize>,
}

#[derive(Clone, Debug)]
struct SmLayerDef {
    name: String,
    states: Vec<usize>,
    has_holds: bool,
    blend_mode: u8,
    mix_value: f32,
    mix_input_cmd_id: CommandId,
    mix_input_idx: Option<usize>,
}

struct StateMachineDef {
    name: String,
    inputs: Vec<SmInputDef>,
    layers: Vec<usize>,
    /// Map from `CommandId` of a child animation definition to `AnimationDef` index.
    compiled: bool,
}

/// Internal lookup handle for definition parts created by parentless `Create`.
#[derive(Clone, Copy, Debug)]
enum DefHandle {
    Animation(usize),
    KeyedObject(usize),
    KeyedProperty(usize),
    KeyFrame { prop_idx: usize, kf_idx: usize },
    Interpolator(u32),
    Follow(usize), // AnimationDef index
    StateMachine(usize),
    SmInput { sm_idx: usize, input_idx: usize },
    SmLayer { layer_idx: usize },
    SmState { state_idx: usize },
    BlendAnim1D { state_idx: usize, anim_slot: usize },
    BlendAnimDirect { state_idx: usize, anim_slot: usize },
    SmTransition(usize),
    SmCondition(usize),
    Event(usize),
    FireEvent(usize),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum SmInputValue {
    Bool(bool),
    Number(f32),
    Trigger(bool),
}

#[derive(Clone, Copy, Debug)]
struct ActiveHapticOwner {
    owner_id: u64,
    owner_node: NodeIdx,
}

#[derive(Clone, Copy, Debug)]
struct TrailingHapticOwner {
    owner_id: u64,
    owner_node: NodeIdx,
    expires_at_sec: f64,
}

#[derive(Clone, Debug)]
struct SmLayerRuntime {
    layer_idx: usize,
    current_state: Option<usize>,
    state_time: f32,
    blend_times: Vec<f32>,
    from_state: Option<(usize, f32)>,
    from_blend_times: Vec<f32>,
    mix_elapsed: f32,
    mix_duration: f32,
    mix_interp_type: u8,
    mix_interp_id: u32,
    owes_pose: bool,
    haptic_owners: Vec<ActiveHapticOwner>,
}

enum PlayingKind {
    Animation {
        def_idx: usize,
        time: f32,
        direction: f32,
        started: bool,
        finished: bool,
        exit_element: Option<NodeIdx>,
        haptic_owners: Vec<ActiveHapticOwner>,
    },
    Follow {
        def_idx: usize,
        source: Option<NodeIdx>,
        needs_reset: bool,
        last_time: Option<f32>,
        haptic_owners: Vec<ActiveHapticOwner>,
    },
    StateMachine {
        def_idx: usize,
        inputs: Vec<SmInputValue>,
        layers: Vec<SmLayerRuntime>,
        started: bool,
    },
}

struct PlayingMotion {
    alive: bool,
    asleep: bool,
    motion_id: CommandId,
    rng_state: u64,
    targets: Vec<Option<NodeIdx>>,
    event_targets: Vec<Option<usize>>,
    trailing_haptic_owners: Vec<TrailingHapticOwner>,
    kind: PlayingKind,
}

/// Authored `PropertyTransition` (60005) spec attached under a target node.
#[derive(Clone, Debug)]
pub struct PropertyTransitionSpec {
    pub alive: bool,
    pub node: NodeIdx,
    pub target: NodeIdx,
    pub property_key: u16,
    pub duration: f32,
    pub delay: f32,
    pub interp_idx: Option<u32>,
    pub reducible: bool,
    pub end_event: Option<String>,
    pub attached_at: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TransitionValue {
    Number(f32),
    Color(ColorInt),
}

impl TransitionValue {
    fn lerp(self, end: Self, t: f32) -> Self {
        match (self, end) {
            (Self::Number(a), Self::Number(b)) => Self::Number(a + (b - a) * t),
            (Self::Color(a), Self::Color(b)) => Self::Color(color_lerp(a, b, t)),
            (_, b) => b,
        }
    }

    fn into_motion_value(self) -> MotionValue {
        match self {
            Self::Number(n) => MotionValue::Number(n),
            Self::Color(c) => MotionValue::Color(c),
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct SpringIvpState {
    omega0: f64,
    zeta: f64,
    x0: f64,
    v0: f64,
    target: f64,
    rest_time: f64,
}

#[derive(Clone, Debug)]
struct RunningPropertyTransition {
    target: NodeIdx,
    property: u16,
    start: TransitionValue,
    end: TransitionValue,
    reversing_start: TransitionValue,
    shortening: f32,
    elapsed: f32,
    delay: f32,
    duration: f32,
    interp: Option<InterpolatorDef>,
    spring_ivp: Option<SpringIvpState>,
    reducible: bool,
    end_event: Option<String>,
}

impl RunningPropertyTransition {
    fn progress_at(&self, elapsed: f32) -> Option<f32> {
        let active = elapsed - self.delay;
        if active < 0.0 {
            return None;
        }
        if self.duration <= 0.0 {
            return Some(1.0);
        }
        Some((active / self.duration).clamp(0.0, 1.0))
    }

    fn output(&self, factor: f32) -> f32 {
        match self.interp {
            Some(interp) => interp.evaluate(factor, self.duration),
            None => factor,
        }
    }

    fn current_value(&self) -> TransitionValue {
        let active = self.elapsed - self.delay;
        if active < 0.0 {
            return self.start;
        }
        if let Some(ivp) = self.spring_ivp {
            let (x, _) = spring_eval_ivp(ivp.omega0, ivp.zeta, ivp.x0, ivp.v0, active as f64);
            return TransitionValue::Number((ivp.target + x) as f32);
        }
        match self.progress_at(self.elapsed) {
            None => self.start,
            Some(f) => self.start.lerp(self.end, self.output(f)),
        }
    }

    fn current_number_velocity(&self) -> f64 {
        let active = self.elapsed - self.delay;
        if active < 0.0 {
            return 0.0;
        }
        if let Some(ivp) = self.spring_ivp {
            return spring_eval_ivp(ivp.omega0, ivp.zeta, ivp.x0, ivp.v0, active as f64).1;
        }
        let (TransitionValue::Number(a), TransitionValue::Number(b)) = (self.start, self.end)
        else {
            return 0.0;
        };
        let span = (b as f64) - (a as f64);
        if span.abs() <= 1e-9 {
            return 0.0;
        }
        match self.interp {
            Some(InterpolatorDef::Spring {
                bounce,
                stiffness,
                damping,
                mass,
            }) => {
                let (w, z) = if stiffness > 0.0 {
                    spring_params_from_physics(stiffness, damping, mass)
                } else {
                    spring_params_from_bounce(self.duration.max(1e-4) as f64, bounce as f64)
                };
                // x(t) = (a - b) * normalized_x(t) => v(t) = -span * normalized_v(t)
                let (_, v_norm) = spring_eval_ivp(w, z, 1.0, 0.0, active as f64);
                -span * v_norm
            }
            _ => {
                // Finite-difference fallback for non-spring transitions retargeting into a spring.
                let dt = 1e-3f32;
                let t0 = (self.elapsed - dt).max(self.delay);
                let t1 = (self.elapsed + dt).min(self.delay + self.duration);
                let h = (t1 - t0) as f64;
                if h <= 1e-6 {
                    return 0.0;
                }
                let f0 = self.progress_at(t0).map_or(0.0, |f| self.output(f)) as f64;
                let f1 = self.progress_at(t1).map_or(1.0, |f| self.output(f)) as f64;
                span * (f1 - f0) / h
            }
        }
    }

    /// Seconds it runs once its delay is over.
    fn active_seconds(&self) -> f64 {
        if let Some(ivp) = self.spring_ivp {
            return ivp.rest_time;
        }
        match self.interp {
            Some(InterpolatorDef::Spring {
                stiffness,
                damping,
                mass,
                ..
            }) if stiffness > 0.0 => {
                let rest = spring_rest_time(stiffness, damping, mass);
                if rest.is_finite() {
                    rest
                } else {
                    f64::from(self.duration)
                }
            }
            _ => f64::from(self.duration),
        }
    }

    fn is_done(&self) -> bool {
        let active = self.elapsed - self.delay;
        active >= 0.0 && f64::from(active) >= self.active_seconds()
    }

    fn seconds_left(&self) -> f32 {
        (f64::from(self.delay - self.elapsed) + self.active_seconds()).max(0.0) as f32
    }
}

/// Smooth spring-driven property flight (for Magic Move / layout transitions).
#[derive(Clone, Copy, Debug)]
pub struct SpringTransition {
    pub target: NodeIdx,
    pub property: u16,
    pub from: f32,
    pub to: f32,
    pub elapsed: f32,
    pub duration: f32,
    pub spring: InterpolatorDef,
}

impl SpringTransition {
    /// Seconds it runs in all.
    fn total_seconds(&self) -> f64 {
        match self.spring {
            InterpolatorDef::Spring {
                stiffness,
                damping,
                mass,
                ..
            } if stiffness > 0.0 => spring_rest_time(stiffness, damping, mass),
            _ => f64::from(self.duration.max(0.0)),
        }
    }

    fn is_done(&self) -> bool {
        f64::from(self.elapsed) >= self.total_seconds()
    }

    fn seconds_left(&self) -> f32 {
        (self.total_seconds() - f64::from(self.elapsed)).max(0.0) as f32
    }
}

/// Typed error returned by checked state machine input accessors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SmInputError {
    NotFound,
    TypeMismatch,
}

/// Natively-flat SoA table owning all motion definitions and active playing motions.
pub struct MotionTable {
    animations: Vec<AnimationDef>,
    keyed_objects: Vec<KeyedObjectBuild>,
    keyed_properties: Vec<KeyedPropertyBuild>,
    interpolators: Vec<InterpolatorDef>,
    state_machines: Vec<StateMachineDef>,
    sm_layers: Vec<SmLayerDef>,
    sm_states: Vec<SmStateDef>,
    sm_transitions: Vec<SmTransitionDef>,
    sm_conditions: Vec<SmConditionDef>,
    events: Vec<MotionEventDef>,
    sm_fire_events: Vec<SmFireEventDef>,

    def_map: CompactU64HashMap<CommandId, DefHandle>,
    /// Active playing motions indexed by `CommandId`.
    playing: Vec<PlayingMotion>,
    motion_map: CompactU64HashMap<CommandId, usize>,
    /// Standalone spring transitions (Magic Move).
    transitions: Vec<SpringTransition>,
    /// Authored `PropertyTransition` specs (zero cost when empty).
    prop_specs: Vec<PropertyTransitionSpec>,
    free_prop_specs: Vec<u32>,
    /// O(1) index from `(target.0 << 16) | property_key` (for `property_key != 0`)
    /// to live `prop_specs` indices targeting that `(node, property)` pair.
    prop_spec_index: CompactU64HashMap<u64, Vec<u32>>,
    /// Running CSS property transitions (ticked before animations).
    running_prop_transitions: Vec<RunningPropertyTransition>,

    /// Reusable scratch buffer for blended writes within a single StateMachine layer.
    blend_scratch: Vec<(NodeIdx, u16, MotionValue)>,
    /// Reusable scratch buffer accumulating multi-layer StateMachine writes before flushing.
    layer_accum: Vec<PropertyWrite>,
    /// Reusable scratch buffer for a single StateMachine layer's writes.
    layer_writes: Vec<PropertyWrite>,
    /// Reusable scratch buffer for blend-state child evaluation.
    eval_scratch: Vec<PropertyWrite>,
    /// Reusable scratch buffers for cross-fading outgoing and incoming pose states.
    blend_from_scratch: Vec<PropertyWrite>,
    blend_to_scratch: Vec<PropertyWrite>,
    /// State transitions observed since the last `drain_state_changes()` call.
    state_changes: Vec<StateChangeReport>,
    /// Motion events (`Event` / `animationcue` / `animationend` / state `entered`) reported since last drain.
    reported_events: Vec<String>,

    /// Sequential parentless-stream cursors matching Rive/NXCB definition order.
    last_animation: Option<usize>,
    last_keyed_object: Option<usize>,
    last_keyed_property: Option<usize>,
    last_state_machine: Option<usize>,
    last_sm_layer: Option<usize>,
    last_sm_state: Option<usize>,
    last_sm_transition: Option<usize>,
    last_sm_fire_owner: Option<SmFireOwner>,
}

impl MotionTable {
    pub fn new() -> Self {
        Self {
            animations: Vec::new(),
            keyed_objects: Vec::new(),
            keyed_properties: Vec::new(),
            interpolators: Vec::new(),
            state_machines: Vec::new(),
            sm_layers: Vec::new(),
            sm_states: Vec::new(),
            sm_transitions: Vec::new(),
            sm_conditions: Vec::new(),
            events: Vec::new(),
            sm_fire_events: Vec::new(),
            def_map: CompactU64HashMap::new(),
            playing: Vec::new(),
            motion_map: CompactU64HashMap::new(),
            transitions: Vec::new(),
            prop_specs: Vec::new(),
            free_prop_specs: Vec::new(),
            prop_spec_index: CompactU64HashMap::new(),
            running_prop_transitions: Vec::new(),
            blend_scratch: Vec::new(),
            layer_accum: Vec::new(),
            layer_writes: Vec::new(),
            eval_scratch: Vec::new(),
            blend_from_scratch: Vec::new(),
            blend_to_scratch: Vec::new(),
            state_changes: Vec::new(),
            reported_events: Vec::new(),
            last_animation: None,
            last_keyed_object: None,
            last_keyed_property: None,
            last_state_machine: None,
            last_sm_layer: None,
            last_sm_state: None,
            last_sm_transition: None,
            last_sm_fire_owner: None,
        }
    }

    #[inline]
    pub fn is_event_definition(&self, id: CommandId) -> bool {
        matches!(self.def_map.get(&id), Some(DefHandle::Event(_)))
    }

    #[inline]
    pub fn resolve_event_def(&self, id: CommandId) -> Option<usize> {
        match self.def_map.get(&id) {
            Some(&DefHandle::Event(idx)) => Some(idx),
            _ => None,
        }
    }

    /// Drain reported motion events (`#m <base> <event>`) since the last step.
    pub fn drain_reported_events(&mut self, out: &mut Vec<String>) {
        out.append(&mut self.reported_events);
    }

    #[inline]
    pub fn is_definition_id(&self, id: CommandId) -> bool {
        self.def_map.contains_key(&id)
    }

    #[inline]
    pub fn is_playable_definition(&self, id: CommandId) -> bool {
        matches!(
            self.def_map.get(&id),
            Some(DefHandle::Animation(_) | DefHandle::StateMachine(_))
        )
    }

    #[inline]
    pub fn is_active_motion(&self, motion_id: CommandId) -> bool {
        self.motion_map
            .get(&motion_id)
            .and_then(|&idx| self.playing.get(idx))
            .is_some_and(|m| m.alive)
    }

    /// Collect the final destination numeric values `(property_key, end_value)`
    /// targeted at `target` by any active one-shot `LinearAnimation` (excluding
    /// follow and exit animations) or running `PropertyTransition`.
    ///
    /// Used when a newly started Layout-mode `BeginFlights` probes the true
    /// resting destination geometry of a carried element whose CSS size
    /// properties are simultaneously eased from the departure value by
    /// `carry_easing`.
    pub fn collect_one_shot_end_numbers(&self, target: NodeIdx, out: &mut Vec<(u16, f32)>) {
        let mut upsert = |prop: u16, val: f32| {
            if !val.is_finite() {
                return;
            }
            if let Some(existing) = out.iter_mut().find(|(p, _)| *p == prop) {
                existing.1 = val;
            } else {
                out.push((prop, val));
            }
        };
        for rt in &self.running_prop_transitions {
            if rt.target == target
                && let TransitionValue::Number(end_val) = rt.end
            {
                upsert(rt.property, end_val);
            }
        }
        for pm in &self.playing {
            if !pm.alive || pm.asleep {
                continue;
            }
            let (def_idx, eval_follow_time, reverse_end) = match pm.kind {
                PlayingKind::Animation {
                    def_idx,
                    direction,
                    finished,
                    exit_element,
                    ..
                } => {
                    if finished || exit_element.is_some() {
                        continue;
                    }
                    let Some(anim) = self.animations.get(def_idx) else {
                        continue;
                    };
                    if !anim.compiled
                        || anim.loop_mode != LoopMode::OneShot
                        || anim.follow.is_some()
                    {
                        continue;
                    }
                    (def_idx, None, direction < 0.0)
                }
                PlayingKind::Follow {
                    def_idx, source, ..
                } => {
                    if source.is_none() {
                        continue;
                    }
                    let Some(anim) = self.animations.get(def_idx) else {
                        continue;
                    };
                    if !anim.compiled {
                        continue;
                    }
                    let Some(follow) = anim.follow else {
                        continue;
                    };
                    let resting_sample = match follow.axis {
                        FOLLOW_AXIS_PRESENTATION => 1.0_f32,
                        FOLLOW_AXIS_PRESENTATION_COVER => 0.0_f32,
                        _ => continue,
                    };
                    let range = follow.range_end - follow.range_start;
                    let progress = if range.abs() > 1e-6 {
                        ((resting_sample - follow.range_start) / range).clamp(0.0, 1.0)
                    } else if resting_sample >= follow.range_end {
                        1.0
                    } else {
                        0.0
                    };
                    let eval_time = anim.start_seconds() + progress * anim.duration_seconds();
                    (def_idx, Some(eval_time), false)
                }
                PlayingKind::StateMachine { .. } => continue,
            };
            let Some(anim) = self.animations.get(def_idx) else {
                continue;
            };
            let follow_frame = eval_follow_time.map(|eval_time| {
                let fps = anim.fps.max(1) as f32;
                let frame_f = if anim.quantize {
                    (eval_time * fps + 1e-5).floor()
                } else {
                    eval_time * fps
                };
                (frame_f, fps)
            });
            for track in &anim.tracks {
                if track.kind != TrackKind::Number || track.range.start >= track.range.end {
                    continue;
                }
                if pm.targets.get(track.slot as usize) != Some(&Some(target)) {
                    continue;
                }
                if let Some((frame_f, fps)) = follow_frame {
                    if let MotionValue::Number(val) =
                        eval_track_value(anim, &self.interpolators, track, frame_f, fps)
                    {
                        upsert(track.property_key, val);
                    }
                } else {
                    let end_idx = if reverse_end {
                        track.range.start as usize
                    } else {
                        track.range.end.saturating_sub(1) as usize
                    };
                    if let Some(&end_val) = anim.kf_f32.get(end_idx) {
                        upsert(track.property_key, end_val);
                    }
                }
            }
        }
    }

    /// Populate `out` with a per-node bitmask (`TRANSFORM_CHAN_*`) of local
    /// transform channels (`x`, `y`, `rotation`, `scale_x`, `scale_y`) currently
    /// driven by an active animation, contributing state-machine blend child,
    /// follow, or property transition in one O(M) pass.
    pub(crate) fn collect_active_transform_channels(&self, out: &mut CompactU64HashMap<NodeIdx, u8>) {
        out.clear();
        let mut mark = |target: NodeIdx, bit: u8| {
            if bit != 0 {
                let prev = out.get(&target).copied().unwrap_or(0);
                out.insert(target, prev | bit);
            }
        };
        for rt in &self.running_prop_transitions {
            mark(rt.target, transform_channel_bit(rt.property));
        }
        for t in &self.transitions {
            mark(t.target, transform_channel_bit(t.property));
        }
        let mut scan_anim = |anim: &AnimationDef, targets: &[Option<NodeIdx>]| {
            if !anim.compiled {
                return;
            }
            for track in &anim.tracks {
                if track.kind != TrackKind::Number || track.range.start >= track.range.end {
                    continue;
                }
                let bit = transform_channel_bit(track.property_key);
                if bit != 0
                    && let Some(Some(t)) = targets.get(track.slot as usize)
                {
                    mark(*t, bit);
                }
            }
        };
        for pm in &self.playing {
            if !pm.alive || pm.asleep {
                continue;
            }
            match &pm.kind {
                PlayingKind::Animation {
                    def_idx,
                    finished,
                    exit_element,
                    ..
                } => {
                    if *finished || exit_element.is_some() {
                        continue;
                    }
                    if let Some(anim) = self.animations.get(*def_idx) {
                        scan_anim(anim, &pm.targets);
                    }
                }
                PlayingKind::Follow {
                    def_idx, source, ..
                } => {
                    if source.is_none() {
                        continue;
                    }
                    if let Some(anim) = self.animations.get(*def_idx) {
                        scan_anim(anim, &pm.targets);
                    }
                }
                PlayingKind::StateMachine { layers, inputs, .. } => {
                    for layer in layers {
                        for state_opt in [layer.from_state.map(|(s, _)| s), layer.current_state] {
                            let Some(sid) = state_opt else { continue };
                            let Some(st) = self.sm_states.get(sid) else {
                                continue;
                            };
                            match &st.kind {
                                SmStateKind::Animation(aidx) => {
                                    if let Some(anim) = self.animations.get(*aidx as usize) {
                                        scan_anim(anim, &pm.targets);
                                    }
                                }
                                SmStateKind::Blend1D {
                                    input_idx, anims, ..
                                } => {
                                    if anims.is_empty() {
                                        continue;
                                    }
                                    let input_val = input_idx
                                        .and_then(|idx| inputs.get(idx))
                                        .map_or(0.0, |v| match *v {
                                            SmInputValue::Number(n) if n.is_finite() => n,
                                            _ => 0.0,
                                        });
                                    if anims.len() == 1 || input_val <= anims[0].value {
                                        if let Some(anim) =
                                            self.animations.get(anims[0].anim_idx as usize)
                                        {
                                            scan_anim(anim, &pm.targets);
                                        }
                                    } else {
                                        let last = anims.len() - 1;
                                        if input_val >= anims[last].value {
                                            if let Some(anim) =
                                                self.animations.get(anims[last].anim_idx as usize)
                                            {
                                                scan_anim(anim, &pm.targets);
                                            }
                                        } else {
                                            let hi = anims.partition_point(|a| a.value < input_val);
                                            let lo = hi.saturating_sub(1);
                                            let denom = anims[hi].value - anims[lo].value;
                                            if denom.abs() <= 1e-6
                                                || (input_val - anims[hi].value).abs() <= 1e-6
                                            {
                                                if let Some(anim) = self
                                                    .animations
                                                    .get(anims[hi].anim_idx as usize)
                                                {
                                                    scan_anim(anim, &pm.targets);
                                                }
                                            } else {
                                                if let Some(anim) = self
                                                    .animations
                                                    .get(anims[lo].anim_idx as usize)
                                                {
                                                    scan_anim(anim, &pm.targets);
                                                }
                                                if let Some(anim) = self
                                                    .animations
                                                    .get(anims[hi].anim_idx as usize)
                                                {
                                                    scan_anim(anim, &pm.targets);
                                                }
                                            }
                                        }
                                    }
                                }
                                SmStateKind::BlendDirect { anims } => {
                                    for ba in anims {
                                        let raw_weight = if ba.source == 1 {
                                            ba.mix_value / 100.0
                                        } else {
                                            ba.input_idx
                                                .and_then(|idx| inputs.get(idx))
                                                .map_or(0.0, |v| match *v {
                                                    SmInputValue::Number(n) if n.is_finite() => {
                                                        n / 100.0
                                                    }
                                                    _ => 0.0,
                                                })
                                        };
                                        if raw_weight.clamp(0.0, 1.0) <= 0.0 {
                                            continue;
                                        }
                                        if let Some(anim) =
                                            self.animations.get(ba.anim_idx as usize)
                                        {
                                            scan_anim(anim, &pm.targets);
                                        }
                                    }
                                }
                                SmStateKind::Entry | SmStateKind::Exit | SmStateKind::Any => {}
                            }
                        }
                    }
                }
            }
        }
    }

    /// Whether any active `AnimationFollow` binds to `FOLLOW_AXIS_PRESENTATION`
    /// or `FOLLOW_AXIS_PRESENTATION_COVER`.
    #[inline]
    pub fn has_active_presentation_follows(&self) -> bool {
        self.playing.iter().any(|m| {
            m.alive
                && !m.asleep
                && matches!(
                    m.kind,
                    PlayingKind::Follow {
                        def_idx,
                        source: Some(_),
                        ..
                    } if self.animations.get(def_idx).is_some_and(|a| {
                        a.compiled
                            && a.follow.is_some_and(|f| {
                                matches!(
                                    f.axis,
                                    FOLLOW_AXIS_PRESENTATION | FOLLOW_AXIS_PRESENTATION_COVER
                                )
                            })
                    })
                )
        })
    }

    #[inline]
    pub fn has_active_time_motions(&self) -> bool {
        !self.transitions.is_empty()
            || !self.running_prop_transitions.is_empty()
            || self.playing.iter().any(|m| {
                m.alive
                    && !m.asleep
                    && match &m.kind {
                        PlayingKind::Animation { finished, .. } => !finished,
                        PlayingKind::Follow { .. } => false,
                        PlayingKind::StateMachine {
                            layers, started, ..
                        } => {
                            if !started {
                                return true;
                            }
                            layers.iter().any(|layer| {
                                if layer.from_state.is_some() || layer.owes_pose {
                                    return true;
                                }
                                let Some(cur_sid) = layer.current_state else {
                                    return false;
                                };
                                let Some(st) = self.sm_states.get(cur_sid) else {
                                    return false;
                                };
                                let (left, loops) = self.state_left(st, layer);
                                matches!(st.kind, SmStateKind::Entry) || loops || left > 0.0
                            })
                        }
                    }
            })
    }

    /// The longest any animation `st` plays has left on `layer`'s clocks, and
    /// whether one of them loops and so never ends.
    fn state_left(&self, st: &SmStateDef, layer: &SmLayerRuntime) -> (f32, bool) {
        let (mut longest, mut loops) = (0.0f32, false);
        let mut count = |aidx: u32, time: Option<f32>| {
            let Some(anim) = self.animations.get(aidx as usize) else {
                return;
            };
            let time = time.unwrap_or_else(|| state_start_time(anim, st.speed));
            match anim.seconds_left(time, anim.speed * st.speed) {
                Some(left) => longest = longest.max(left),
                None => loops = true,
            }
        };
        match &st.kind {
            SmStateKind::Animation(aidx) => count(*aidx, Some(layer.state_time)),
            SmStateKind::Blend1D { anims, .. } => {
                for (i, one) in anims.iter().enumerate() {
                    count(one.anim_idx, layer.blend_times.get(i).copied());
                }
            }
            SmStateKind::BlendDirect { anims } => {
                for (i, one) in anims.iter().enumerate() {
                    count(one.anim_idx, layer.blend_times.get(i).copied());
                }
            }
            SmStateKind::Entry | SmStateKind::Any | SmStateKind::Exit => {}
        }
        (longest, loops)
    }

    /// Seconds until every running motion that ends has ended, or `None` when
    /// none is running: loops, follows and held layers never end by
    /// themselves, so they count for nothing.
    ///
    /// A layer counts the state it is in. One that waits before it plays has
    /// its play still to come once the wait is stepped, so a caller that wants
    /// the end asks again until this is `None`.
    pub fn seconds_to_end(&self) -> Option<f32> {
        let transitions = self
            .running_prop_transitions
            .iter()
            .map(RunningPropertyTransition::seconds_left)
            .chain(self.transitions.iter().map(SpringTransition::seconds_left));
        let playing = self
            .playing
            .iter()
            .filter(|motion| motion.alive && !motion.asleep)
            .filter_map(|motion| match &motion.kind {
                PlayingKind::Animation {
                    def_idx,
                    time,
                    direction,
                    finished: false,
                    ..
                } => {
                    let anim = self.animations.get(*def_idx)?;
                    let speed = anim.speed.abs() * direction;
                    (speed != 0.0).then(|| anim.seconds_left(*time, speed))?
                }
                PlayingKind::Animation { .. } | PlayingKind::Follow { .. } => None,
                PlayingKind::StateMachine { started: false, .. } => Some(0.0),
                PlayingKind::StateMachine { layers, .. } => layers
                    .iter()
                    .filter(|layer| !layer.owes_pose)
                    .map(|layer| {
                        let mix = layer
                            .from_state
                            .map_or(0.0, |_| layer.mix_duration - layer.mix_elapsed);
                        layer
                            .current_state
                            .and_then(|sid| self.sm_states.get(sid))
                            .map_or(mix, |st| self.state_left(st, layer).0.max(mix))
                    })
                    .filter(|left| *left > 0.0)
                    .reduce(f32::max),
            });
        transitions
            .chain(playing)
            .filter(|left| left.is_finite())
            .reduce(f32::max)
    }

    /// Return `(width_keyed, height_keyed)` for a compiled or uncompiled
    /// `LinearAnimation` definition (used by `LeavingLayoutState` on `Drop { exit }`).
    pub fn animation_keys_size_axes(&self, def_id: CommandId) -> (bool, bool) {
        let Some(&DefHandle::Animation(def_idx)) = self.def_map.get(&def_id) else {
            return (false, false);
        };
        let Some(anim) = self.animations.get(def_idx) else {
            return (false, false);
        };
        let mut width_keyed = false;
        let mut height_keyed = false;
        let check_key = |k: u16, wk: &mut bool, hk: &mut bool| {
            if k == nux_kernels::css_layout::keys::WIDTH_KIND + 1
                || k == nux_kernels::css_layout::keys::WIDTH_KIND + 2
                || k == 7
            {
                *wk = true;
            }
            if k == nux_kernels::css_layout::keys::HEIGHT_KIND + 1
                || k == nux_kernels::css_layout::keys::HEIGHT_KIND + 2
                || k == 8
            {
                *hk = true;
            }
        };
        if anim.compiled {
            for t in &anim.tracks {
                check_key(t.property_key, &mut width_keyed, &mut height_keyed);
            }
        } else {
            for &ko_idx in &anim.keyed_objects {
                if let Some(ko) = self.keyed_objects.get(ko_idx) {
                    for &kp_idx in &ko.properties {
                        if let Some(kp) = self.keyed_properties.get(kp_idx) {
                            check_key(kp.property_key, &mut width_keyed, &mut height_keyed);
                        }
                    }
                }
            }
        }
        (width_keyed, height_keyed)
    }

    /// Allocate a `PropertyTransition` (60005) spec under `target`.
    pub fn alloc_property_transition(
        &mut self,
        node: NodeIdx,
        target: NodeIdx,
        presentation_tick: u64,
    ) -> u32 {
        let spec = PropertyTransitionSpec {
            alive: true,
            node,
            target,
            property_key: 0,
            duration: 0.0,
            delay: 0.0,
            interp_idx: None,
            reducible: false,
            end_event: None,
            attached_at: presentation_tick,
        };
        if let Some(id) = self.free_prop_specs.pop() {
            if let Some(slot) = self.prop_specs.get_mut(id as usize) {
                *slot = spec;
            }
            id
        } else {
            let id = self.prop_specs.len() as u32;
            self.prop_specs.push(spec);
            id
        }
    }

    #[inline]
    fn prop_spec_key(target: NodeIdx, property: u16) -> u64 {
        ((target.0 as u64) << 16) | u64::from(property)
    }

    fn unindex_prop_spec(&mut self, target: NodeIdx, property: u16, id: u32) {
        if property == 0 {
            return;
        }
        let map_key = Self::prop_spec_key(target, property);
        if let Some(bucket) = self.prop_spec_index.get_mut(&map_key) {
            if let Some(pos) = bucket.iter().position(|&existing| existing == id) {
                bucket.swap_remove(pos);
            }
            if bucket.is_empty() {
                self.prop_spec_index.remove(&map_key);
            }
        }
    }

    fn index_prop_spec(&mut self, target: NodeIdx, property: u16, id: u32) {
        if property == 0 {
            return;
        }
        let Some(bucket) = self
            .prop_spec_index
            .get_or_default(Self::prop_spec_key(target, property))
        else {
            return;
        };
        if !bucket.contains(&id) {
            bucket.push(id);
        }
    }

    /// O(1) check for whether any live `PropertyTransition` spec watches `(target, property)`.
    #[inline]
    pub fn has_property_transition_for(&self, target: NodeIdx, property: u16) -> bool {
        property != 0
            && !self.prop_spec_index.is_empty()
            && self
                .prop_spec_index
                .contains_key(&Self::prop_spec_key(target, property))
    }

    /// Look up the highest-priority live `PropertyTransition` spec and its resolved
    /// interpolator watching `(target, property)`, without starting a transition.
    pub fn lookup_property_transition(
        &self,
        target: NodeIdx,
        property: u16,
    ) -> Option<(&PropertyTransitionSpec, Option<InterpolatorDef>)> {
        if property == 0 || self.prop_spec_index.is_empty() {
            return None;
        }
        let spec_id = self
            .prop_spec_index
            .get(&Self::prop_spec_key(target, property))?
            .iter()
            .copied()
            .max()?;
        let spec = self.prop_specs.get(spec_id as usize).filter(|s| s.alive)?;
        let interp = spec
            .interp_idx
            .and_then(|i| self.interpolators.get(i as usize).copied());
        Some((spec, interp))
    }

    pub fn retire_property_transition(&mut self, id: u32) {
        let retired = if let Some(spec) = self.prop_specs.get_mut(id as usize)
            && spec.alive
        {
            let target = spec.target;
            let key = spec.property_key;
            spec.alive = false;
            self.free_prop_specs.push(id);
            self.running_prop_transitions
                .retain(|r| !(r.target == target && r.property == key));
            Some((target, key))
        } else {
            None
        };
        if let Some((target, key)) = retired {
            self.unindex_prop_spec(target, key, id);
        }
    }

    /// Remove any running transitions owned by a dropped `node`.
    pub fn cancel_transitions_for_node(&mut self, node: NodeIdx) {
        self.running_prop_transitions.retain(|r| r.target != node);
        self.transitions.retain(|t| t.target != node);
    }

    pub fn set_property_transition_property(
        &mut self,
        id: u32,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let interp_lookup = match (property, value) {
            (PROP_PROP_TRANSITION_INTERP_ID, BorrowedValue::Id(crate::id::ObjectRef::Id(cid))) => {
                match self.def_map.get(&cid) {
                    Some(&DefHandle::Interpolator(i)) => Some(Some(i)),
                    _ => Some(None),
                }
            }
            (PROP_PROP_TRANSITION_INTERP_ID, BorrowedValue::Unsigned(idx)) => {
                if idx == u32::MAX {
                    Some(None)
                } else {
                    Some(Some(idx))
                }
            }
            _ => None,
        };
        let Some(spec) = self.prop_specs.get_mut(id as usize) else {
            return false;
        };
        if !spec.alive {
            return false;
        }
        let mut cancel_running: Option<(NodeIdx, u16)> = None;
        let mut reindex_key: Option<(NodeIdx, u16, u16)> = None;
        let changed = match (property, value) {
            (PROP_PROP_TRANSITION_KEY, BorrowedValue::Unsigned(v)) => {
                let k = v as u16;
                let old_key = spec.property_key;
                let c = old_key != k;
                if c {
                    cancel_running = Some((spec.target, old_key));
                    reindex_key = Some((spec.target, old_key, k));
                }
                spec.property_key = k;
                c
            }
            (PROP_PROP_TRANSITION_DURATION, BorrowedValue::Number(v)) => {
                let next = v.max(0.0);
                let c = spec.duration.to_bits() != next.to_bits();
                spec.duration = next;
                if spec.duration + spec.delay <= 0.0 {
                    cancel_running = Some((spec.target, spec.property_key));
                }
                c
            }
            (PROP_PROP_TRANSITION_DELAY, BorrowedValue::Number(v)) => {
                let c = spec.delay.to_bits() != v.to_bits();
                spec.delay = v;
                if spec.duration + spec.delay <= 0.0 {
                    cancel_running = Some((spec.target, spec.property_key));
                }
                c
            }
            (PROP_PROP_TRANSITION_INTERP_ID, _) => {
                if let Some(i) = interp_lookup {
                    let c = spec.interp_idx != i;
                    spec.interp_idx = i;
                    c
                } else {
                    false
                }
            }
            (PROP_PROP_TRANSITION_REDUCIBLE, BorrowedValue::Bool(v)) => {
                let c = spec.reducible != v;
                spec.reducible = v;
                c
            }
            (PROP_PROP_TRANSITION_END_EVENT, BorrowedValue::Text(s)) => {
                let next = if s.is_empty() {
                    None
                } else {
                    Some(s.to_owned())
                };
                let c = spec.end_event != next;
                spec.end_event = next;
                c
            }
            _ => false,
        };
        if let Some((target, old_key, new_key)) = reindex_key {
            self.unindex_prop_spec(target, old_key, id);
            self.index_prop_spec(target, new_key, id);
        }
        if let Some((target, key)) = cancel_running {
            self.running_prop_transitions
                .retain(|r| !(r.target == target && r.property == key));
        }
        changed
    }

    /// Attempt to start or retarget a CSS property transition for a host driver write.
    ///
    /// Returns `Some(initial_value)` when a transition owns the write (so the caller
    /// should write `initial_value` instead of landing `new_value` immediately), or
    /// `None` when the write should land immediately (no matching spec, no before-change
    /// style, reduced motion on a reducible spec, or combined length <= 0).
    pub fn try_start_property_transition(
        &mut self,
        target: NodeIdx,
        property: u16,
        current_value: TransitionValue,
        new_value: TransitionValue,
        presentation_tick: u64,
        reduce_motion: bool,
        target_visible: bool,
    ) -> Option<TransitionValue> {
        if property == 0 || self.prop_spec_index.is_empty() {
            return None;
        }
        let spec_id = self
            .prop_spec_index
            .get(&Self::prop_spec_key(target, property))?
            .iter()
            .copied()
            .max()?;
        let spec = self
            .prop_specs
            .get(spec_id as usize)
            .filter(|s| s.alive)?
            .clone();

        // CSS Transitions 1: no before-change style, hidden, or reduced motion lands at once.
        if !target_visible
            || spec.attached_at >= presentation_tick
            || (reduce_motion && spec.reducible)
        {
            self.running_prop_transitions
                .retain(|r| !(r.target == target && r.property == property));
            return None;
        }

        let interp = spec
            .interp_idx
            .and_then(|i| self.interpolators.get(i as usize).copied());
        let is_physics_spring = matches!(
            interp,
            Some(InterpolatorDef::Spring { stiffness, .. }) if stiffness > 0.0
        );
        let duration = match interp {
            Some(InterpolatorDef::Spring {
                stiffness,
                damping,
                mass,
                ..
            }) if stiffness > 0.0 => {
                let rest = spring_rest_time(stiffness, damping, mass);
                if rest.is_finite() {
                    rest as f32
                } else {
                    spec.duration.max(0.0)
                }
            }
            _ => spec.duration.max(0.0),
        };
        if duration + spec.delay <= 0.0 {
            self.running_prop_transitions
                .retain(|r| !(r.target == target && r.property == property));
            return None;
        }

        if let Some(pos) = self
            .running_prop_transitions
            .iter()
            .position(|r| r.target == target && r.property == property)
        {
            let existing = &self.running_prop_transitions[pos];
            if existing.end == new_value {
                return Some(existing.current_value());
            }
            let shown = existing.current_value();
            if shown == new_value {
                self.running_prop_transitions.swap_remove(pos);
                return None;
            }
            let live_vel = existing.current_number_velocity();
            let (reversing_start, shortening) = if existing.reversing_start == new_value {
                let out = existing
                    .progress_at(existing.elapsed)
                    .map_or(0.0, |f| existing.output(f));
                let s = (out * existing.shortening + (1.0 - existing.shortening))
                    .abs()
                    .clamp(0.0, 1.0);
                (existing.end, s)
            } else {
                (shown, 1.0)
            };
            let next_duration = if is_physics_spring {
                duration
            } else {
                duration * shortening
            };
            let spring_ivp = match (interp, shown, new_value) {
                (
                    Some(InterpolatorDef::Spring {
                        bounce,
                        stiffness,
                        damping,
                        mass,
                    }),
                    TransitionValue::Number(cur),
                    TransitionValue::Number(dst),
                ) if live_vel.abs() > 1e-6 => {
                    let (w, z) = if stiffness > 0.0 {
                        spring_params_from_physics(stiffness, damping, mass)
                    } else {
                        spring_params_from_bounce(next_duration.max(1e-4) as f64, bounce as f64)
                    };
                    let x0 = (cur as f64) - (dst as f64);
                    let rest_time = spring_ivp_rest_time(w, z, x0, live_vel);
                    Some(SpringIvpState {
                        omega0: w,
                        zeta: z,
                        x0,
                        v0: live_vel,
                        target: dst as f64,
                        rest_time,
                    })
                }
                _ => None,
            };
            let next = RunningPropertyTransition {
                target,
                property,
                start: shown,
                end: new_value,
                reversing_start,
                shortening,
                elapsed: 0.0,
                delay: if spec.delay < 0.0 {
                    spec.delay * shortening
                } else {
                    spec.delay
                },
                duration: spring_ivp.map_or(next_duration, |ivp| ivp.rest_time as f32),
                interp,
                spring_ivp,
                reducible: spec.reducible,
                end_event: spec.end_event.clone(),
            };
            let initial = next.current_value();
            self.running_prop_transitions[pos] = next;
            return Some(initial);
        }

        if current_value == new_value {
            return None;
        }
        let next = RunningPropertyTransition {
            target,
            property,
            start: current_value,
            end: new_value,
            reversing_start: current_value,
            shortening: 1.0,
            elapsed: 0.0,
            delay: spec.delay,
            duration,
            interp,
            spring_ivp: None,
            reducible: spec.reducible,
            end_event: spec.end_event,
        };
        let initial = next.current_value();
        self.running_prop_transitions.push(next);
        Some(initial)
    }

    /// Immediately land all currently running `reducible` property transitions
    /// (called when host enables reduced motion mid-flight).
    pub fn drain_reducible_transitions(&mut self) -> Vec<PropertyWrite> {
        let mut landed = Vec::new();
        let mut i = 0;
        while i < self.running_prop_transitions.len() {
            if self.running_prop_transitions[i].reducible {
                let tr = self.running_prop_transitions.swap_remove(i);
                landed.push(PropertyWrite {
                    target: tr.target,
                    property: tr.property,
                    value: tr.end.into_motion_value(),
                });
                if let Some(ev) = tr.end_event {
                    let still_active = self
                        .running_prop_transitions
                        .iter()
                        .any(|r| r.end_event.as_deref() == Some(ev.as_str()));
                    if !still_active {
                        self.reported_events.push(ev);
                    }
                }
            } else {
                i += 1;
            }
        }
        landed
    }

    /// Drain state-machine transition reports recorded since the last step.
    pub fn drain_state_changes(&mut self, out: &mut Vec<StateChangeReport>) {
        out.append(&mut self.state_changes);
    }

    /// Snapshot all currently active live `StateMachine` layer states (non-asleep).
    pub fn active_state_machine_states(&self) -> Vec<ActiveStateMachineState> {
        let mut out = Vec::new();
        for playing in &self.playing {
            if !playing.alive || playing.asleep {
                continue;
            }
            let PlayingKind::StateMachine {
                def_idx, layers, ..
            } = &playing.kind
            else {
                continue;
            };
            let machine_name = self
                .state_machines
                .get(*def_idx)
                .map(|sm| sm.name.clone())
                .unwrap_or_default();
            for (layer_index, layer_rt) in layers.iter().enumerate() {
                let Some(cur_sid) = layer_rt.current_state else {
                    continue;
                };
                let Some(layer_def) = self.sm_layers.get(layer_rt.layer_idx) else {
                    continue;
                };
                let authored_state_index = if self
                    .sm_states
                    .get(cur_sid)
                    .is_some_and(|st| st.kind.is_pose_state())
                {
                    let mut ord = 0usize;
                    let mut found = None;
                    for &sid in &layer_def.states {
                        if sid == cur_sid {
                            found = Some(ord);
                            break;
                        }
                        if self
                            .sm_states
                            .get(sid)
                            .is_some_and(|st| st.kind.is_pose_state())
                        {
                            ord = ord.saturating_add(1);
                        }
                    }
                    found
                } else {
                    None
                };
                out.push(ActiveStateMachineState {
                    motion_id: playing.motion_id,
                    machine_name: machine_name.clone(),
                    layer_index,
                    layer_name: layer_def.name.clone(),
                    state_index: cur_sid,
                    authored_state_index,
                });
            }
        }
        out
    }

    #[inline]
    pub fn active_property_transition_count(&self) -> usize {
        self.running_prop_transitions.len()
    }

    /// Cancels any active property or standalone spring transition targeting
    /// `(target, property)` (normalizing alternate transform axis aliases)
    /// without disturbing unrelated transitions.
    /// Returns `true` if at least one active transition was canceled.
    #[inline]
    pub fn cancel_property_transition(&mut self, target: NodeIdx, property: u16) -> bool {
        #[inline]
        const fn canonical_transition_property(property: u16) -> u16 {
            match property {
                crate::scene::PROP_NODE_X_ALT => crate::scene::PROP_NODE_X,
                crate::scene::PROP_NODE_Y_ALT => crate::scene::PROP_NODE_Y,
                other => other,
            }
        }
        let canonical = canonical_transition_property(property);
        let before_prop = self.running_prop_transitions.len();
        self.running_prop_transitions.retain(|tr| {
            !(tr.target == target && canonical_transition_property(tr.property) == canonical)
        });
        let before_spring = self.transitions.len();
        self.transitions.retain(|tr| {
            !(tr.target == target && canonical_transition_property(tr.property) == canonical)
        });
        self.running_prop_transitions.len() != before_prop
            || self.transitions.len() != before_spring
    }

    /// Create a motion definition part (`LinearAnimation`, `KeyedObject`, `KeyFrame*`,
    /// `Interpolator`, `AnimationFollow`, `StateMachine`, `Layer`, `State`, `Transition`, `Condition`).
    pub fn create_part(
        &mut self,
        id: CommandId,
        part: MotionPart,
        parent: Option<CommandId>,
    ) -> bool {
        let parent_handle = parent.and_then(|pid| self.def_map.get(&pid).copied());
        let handle = match part {
            MotionPart::Animation => {
                let idx = self.animations.len();
                self.animations.push(AnimationDef::new());
                self.last_animation = Some(idx);
                self.last_keyed_object = None;
                self.last_keyed_property = None;
                DefHandle::Animation(idx)
            }
            MotionPart::KeyedObject => {
                let anim_idx = match parent_handle {
                    Some(DefHandle::Animation(i)) => i,
                    None => match self.last_animation {
                        Some(i) => i,
                        None => return false,
                    },
                    _ => return false,
                };
                let ko_idx = self.keyed_objects.len();
                self.keyed_objects.push(KeyedObjectBuild {
                    slot: 0,
                    properties: Vec::new(),
                });
                if let Some(anim) = self.animations.get_mut(anim_idx) {
                    anim.keyed_objects.push(ko_idx);
                    anim.compiled = false;
                }
                self.last_keyed_object = Some(ko_idx);
                self.last_keyed_property = None;
                DefHandle::KeyedObject(ko_idx)
            }
            MotionPart::KeyedProperty => {
                let ko_idx = match parent_handle {
                    Some(DefHandle::KeyedObject(i)) => i,
                    None => match self.last_keyed_object {
                        Some(i) => i,
                        None => return false,
                    },
                    _ => return false,
                };
                let kp_idx = self.keyed_properties.len();
                self.keyed_properties.push(KeyedPropertyBuild {
                    property_key: 0,
                    kind: TrackKind::Number,
                    raw_frames: Vec::new(),
                });
                if let Some(ko) = self.keyed_objects.get_mut(ko_idx) {
                    ko.properties.push(kp_idx);
                }
                self.last_keyed_property = Some(kp_idx);
                DefHandle::KeyedProperty(kp_idx)
            }
            MotionPart::KeyFrameDouble
            | MotionPart::KeyFrameColor
            | MotionPart::KeyFrameBool
            | MotionPart::KeyFrameId
            | MotionPart::KeyFrameUint
            | MotionPart::KeyFrameCallback
            | MotionPart::KeyFrameHaptic => {
                let prop_idx = match parent_handle {
                    Some(DefHandle::KeyedProperty(i)) => i,
                    None => match self.last_keyed_property {
                        Some(i) => i,
                        None => return false,
                    },
                    _ => return false,
                };
                let kind = match part {
                    MotionPart::KeyFrameColor => TrackKind::Color,
                    MotionPart::KeyFrameBool => TrackKind::Bool,
                    MotionPart::KeyFrameId | MotionPart::KeyFrameUint => TrackKind::Unsigned,
                    MotionPart::KeyFrameCallback => TrackKind::Callback,
                    MotionPart::KeyFrameHaptic => TrackKind::Haptic,
                    _ => TrackKind::Number,
                };
                let kf_idx = if let Some(prop) = self.keyed_properties.get_mut(prop_idx) {
                    prop.kind = kind;
                    let idx = prop.raw_frames.len();
                    prop.raw_frames.push(RawKeyFrame {
                        frame: 0,
                        interp_type: 1, // Linear default
                        interp_id: u32::MAX,
                        f32_val: 0.0,
                        u32_val: 0,
                        bool_val: false,
                        haptic_duration_ms: 30,
                        haptic_intensity: 0.5,
                    });
                    idx
                } else {
                    return false;
                };
                DefHandle::KeyFrame { prop_idx, kf_idx }
            }
            MotionPart::CubicEase => {
                let idx = self.interpolators.len() as u32;
                self.interpolators.push(InterpolatorDef::CubicEase {
                    x1: 0.42,
                    y1: 0.0,
                    x2: 0.58,
                    y2: 1.0,
                });
                DefHandle::Interpolator(idx)
            }
            MotionPart::CubicValue => {
                let idx = self.interpolators.len() as u32;
                self.interpolators.push(InterpolatorDef::CubicValue {
                    x1: 0.42,
                    y1: 0.0,
                    x2: 0.58,
                    y2: 1.0,
                });
                DefHandle::Interpolator(idx)
            }
            MotionPart::Elastic => {
                let idx = self.interpolators.len() as u32;
                self.interpolators.push(InterpolatorDef::Elastic {
                    easing: 1, // EaseOut default
                    amplitude: 1.0,
                    period: 0.5,
                });
                DefHandle::Interpolator(idx)
            }
            MotionPart::Spring => {
                let idx = self.interpolators.len() as u32;
                self.interpolators.push(InterpolatorDef::Spring {
                    bounce: 0.0,
                    stiffness: 0.0,
                    damping: 10.0,
                    mass: 1.0,
                });
                DefHandle::Interpolator(idx)
            }
            MotionPart::Follow => {
                let anim_idx = match parent_handle {
                    Some(DefHandle::Animation(i)) => i,
                    None => match self.last_animation {
                        Some(i) => i,
                        None => return false,
                    },
                    _ => return false,
                };
                if let Some(anim) = self.animations.get_mut(anim_idx) {
                    anim.follow = Some(FollowDef::default());
                }
                DefHandle::Follow(anim_idx)
            }
            MotionPart::StateMachine => {
                let idx = self.state_machines.len();
                self.state_machines.push(StateMachineDef {
                    name: String::new(),
                    inputs: Vec::new(),
                    layers: Vec::new(),
                    compiled: false,
                });
                self.last_state_machine = Some(idx);
                self.last_sm_layer = None;
                self.last_sm_state = None;
                self.last_sm_transition = None;
                DefHandle::StateMachine(idx)
            }
            MotionPart::SmBool | MotionPart::SmNumber | MotionPart::SmTrigger => {
                let sm_idx = match parent_handle {
                    Some(DefHandle::StateMachine(i)) => i,
                    None => match self.last_state_machine {
                        Some(i) => i,
                        None => return false,
                    },
                    _ => return false,
                };
                let default = match part {
                    MotionPart::SmBool => SmInputKind::Bool(false),
                    MotionPart::SmNumber => SmInputKind::Number(0.0),
                    _ => SmInputKind::Trigger,
                };
                let input_idx = if let Some(sm) = self.state_machines.get_mut(sm_idx) {
                    let idx = sm.inputs.len();
                    sm.inputs.push(SmInputDef {
                        cmd_id: id,
                        name: String::new(),
                        default,
                    });
                    sm.compiled = false;
                    idx
                } else {
                    return false;
                };
                DefHandle::SmInput { sm_idx, input_idx }
            }
            MotionPart::SmLayer => {
                let sm_idx = match parent_handle {
                    Some(DefHandle::StateMachine(i)) => i,
                    None => match self.last_state_machine {
                        Some(i) => i,
                        None => return false,
                    },
                    _ => return false,
                };
                let layer_idx = self.sm_layers.len();
                self.sm_layers.push(SmLayerDef {
                    name: String::new(),
                    states: Vec::new(),
                    has_holds: false,
                    blend_mode: 0,
                    mix_value: 1.0,
                    mix_input_cmd_id: 0,
                    mix_input_idx: None,
                });
                if let Some(sm) = self.state_machines.get_mut(sm_idx) {
                    sm.layers.push(layer_idx);
                    sm.compiled = false;
                }
                self.last_sm_layer = Some(layer_idx);
                self.last_sm_state = None;
                self.last_sm_transition = None;
                DefHandle::SmLayer { layer_idx }
            }
            MotionPart::AnimState
            | MotionPart::AnyState
            | MotionPart::EntryState
            | MotionPart::ExitState
            | MotionPart::BlendState1D
            | MotionPart::BlendStateDirect => {
                let layer_idx = match parent_handle {
                    Some(DefHandle::SmLayer { layer_idx }) => layer_idx,
                    None => match self.last_sm_layer {
                        Some(i) => i,
                        None => return false,
                    },
                    _ => return false,
                };
                let kind = match part {
                    MotionPart::EntryState => SmStateKind::Entry,
                    MotionPart::AnyState => SmStateKind::Any,
                    MotionPart::ExitState => SmStateKind::Exit,
                    MotionPart::BlendState1D => SmStateKind::Blend1D {
                        input_cmd_id: 0,
                        input_idx: None,
                        anims: Vec::new(),
                    },
                    MotionPart::BlendStateDirect => SmStateKind::BlendDirect { anims: Vec::new() },
                    _ => SmStateKind::Animation(u32::MAX),
                };
                let state_idx = self.sm_states.len();
                self.sm_states.push(SmStateDef {
                    cmd_id: id,
                    kind,
                    speed: 1.0,
                    flags: 0,
                    transitions: Vec::new(),
                    fire_events: Vec::new(),
                });
                if let Some(layer) = self.sm_layers.get_mut(layer_idx) {
                    layer.states.push(state_idx);
                }
                self.last_sm_state = Some(state_idx);
                self.last_sm_transition = None;
                self.last_sm_fire_owner = Some(SmFireOwner::State(state_idx));
                DefHandle::SmState { state_idx }
            }
            MotionPart::BlendAnim1D => {
                let state_idx = match parent_handle {
                    Some(DefHandle::SmState { state_idx }) => state_idx,
                    None => match self.last_sm_state {
                        Some(i) => i,
                        None => return false,
                    },
                    _ => return false,
                };
                let Some(st) = self.sm_states.get_mut(state_idx) else {
                    return false;
                };
                let SmStateKind::Blend1D { anims, .. } = &mut st.kind else {
                    return false;
                };
                let anim_slot = anims.len();
                anims.push(BlendAnim1DDef {
                    anim_cmd_id: 0,
                    anim_idx: u32::MAX,
                    value: 0.0,
                });
                DefHandle::BlendAnim1D {
                    state_idx,
                    anim_slot,
                }
            }
            MotionPart::BlendAnimDirect => {
                let state_idx = match parent_handle {
                    Some(DefHandle::SmState { state_idx }) => state_idx,
                    None => match self.last_sm_state {
                        Some(i) => i,
                        None => return false,
                    },
                    _ => return false,
                };
                let Some(st) = self.sm_states.get_mut(state_idx) else {
                    return false;
                };
                let SmStateKind::BlendDirect { anims } = &mut st.kind else {
                    return false;
                };
                let anim_slot = anims.len();
                anims.push(BlendAnimDirectDef {
                    anim_cmd_id: 0,
                    anim_idx: u32::MAX,
                    input_cmd_id: 0,
                    input_idx: None,
                    mix_value: 100.0,
                    source: 0,
                });
                DefHandle::BlendAnimDirect {
                    state_idx,
                    anim_slot,
                }
            }
            MotionPart::Transition => {
                let state_idx = match parent_handle {
                    Some(DefHandle::SmState { state_idx }) => state_idx,
                    None => match self.last_sm_state {
                        Some(i) => i,
                        None => return false,
                    },
                    _ => return false,
                };
                let trans_idx = self.sm_transitions.len();
                self.sm_transitions.push(SmTransitionDef {
                    state_to_cmd_id: 0,
                    state_to_idx: None,
                    flags: 0,
                    duration_ms: 0,
                    exit_time: 0,
                    interp_type: 1,
                    interp_id: u32::MAX,
                    is_hold: false,
                    random_weight: 1,
                    conditions: Vec::new(),
                    fire_events: Vec::new(),
                });
                if let Some(st) = self.sm_states.get_mut(state_idx) {
                    st.transitions.push(trans_idx);
                }
                self.last_sm_transition = Some(trans_idx);
                self.last_sm_fire_owner = Some(SmFireOwner::Transition(trans_idx));
                DefHandle::SmTransition(trans_idx)
            }
            MotionPart::Event => {
                let ev_idx = self.events.len();
                self.events.push(MotionEventDef {
                    name: String::new(),
                });
                DefHandle::Event(ev_idx)
            }
            MotionPart::FireEvent => {
                let owner = match parent_handle {
                    Some(DefHandle::SmState { state_idx }) => SmFireOwner::State(state_idx),
                    Some(DefHandle::SmTransition(tr_idx)) => SmFireOwner::Transition(tr_idx),
                    None => match self.last_sm_fire_owner {
                        Some(o) => o,
                        None => return false,
                    },
                    _ => return false,
                };
                let fe_idx = self.sm_fire_events.len();
                self.sm_fire_events.push(SmFireEventDef {
                    event_cmd_id: 0,
                    event_idx: None,
                    occurs: 0,
                });
                match owner {
                    SmFireOwner::State(state_idx) => {
                        if let Some(st) = self.sm_states.get_mut(state_idx) {
                            st.fire_events.push(fe_idx);
                        }
                    }
                    SmFireOwner::Transition(tr_idx) => {
                        if let Some(tr) = self.sm_transitions.get_mut(tr_idx) {
                            tr.fire_events.push(fe_idx);
                        }
                    }
                }
                DefHandle::FireEvent(fe_idx)
            }
            MotionPart::CondBool | MotionPart::CondNumber | MotionPart::CondTrigger => {
                let trans_idx = match parent_handle {
                    Some(DefHandle::SmTransition(i)) => i,
                    None => match self.last_sm_transition {
                        Some(i) => i,
                        None => return false,
                    },
                    _ => return false,
                };
                let cond_idx = self.sm_conditions.len();
                self.sm_conditions.push(SmConditionDef {
                    input_cmd_id: 0,
                    input_idx: None,
                    op: 0,
                    rhs: 0.0,
                });
                if let Some(tr) = self.sm_transitions.get_mut(trans_idx) {
                    tr.conditions.push(cond_idx);
                }
                DefHandle::SmCondition(cond_idx)
            }
        };
        self.def_map.insert(id, handle);
        true
    }

    /// Set a property on a motion definition part created via [`Self::create_part`].
    pub fn set_part_property(
        &mut self,
        id: CommandId,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let Some(&handle) = self.def_map.get(&id) else {
            return false;
        };
        match handle {
            DefHandle::Animation(idx) => {
                let Some(anim) = self.animations.get_mut(idx) else {
                    return false;
                };
                anim.compiled = false;
                match (property, value) {
                    (PROP_ANIM_FPS, BorrowedValue::Unsigned(v)) => anim.fps = v.max(1),
                    (PROP_ANIM_DURATION, BorrowedValue::Unsigned(v)) => anim.duration = v,
                    (PROP_ANIM_SPEED, BorrowedValue::Number(v)) => anim.speed = v,
                    (PROP_ANIM_LOOP, BorrowedValue::Unsigned(v)) => {
                        anim.loop_mode = LoopMode::from_u32(v);
                    }
                    (PROP_ANIM_WORK_START, BorrowedValue::Unsigned(v)) => anim.work_start = v,
                    (PROP_ANIM_WORK_END, BorrowedValue::Unsigned(v)) => anim.work_end = v,
                    (PROP_ANIM_ENABLE_WORK_AREA, BorrowedValue::Bool(v)) => {
                        anim.enable_work_area = v;
                    }
                    (PROP_ANIM_QUANTIZE, BorrowedValue::Bool(v)) => anim.quantize = v,
                    (PROP_ANIM_QUANTIZE, BorrowedValue::Number(v)) => anim.quantize = v > 0.0,
                    _ => return false,
                }
                true
            }
            DefHandle::KeyedObject(ko_idx) => {
                if property == PROP_KEYED_OBJECT_ID
                    && let BorrowedValue::Unsigned(slot) = value
                    && let Some(ko) = self.keyed_objects.get_mut(ko_idx)
                {
                    ko.slot = slot;
                    return true;
                }
                false
            }
            DefHandle::KeyedProperty(kp_idx) => {
                if property == PROP_KEYED_PROPERTY_KEY
                    && let BorrowedValue::Unsigned(key) = value
                    && let Some(kp) = self.keyed_properties.get_mut(kp_idx)
                {
                    kp.property_key = key as u16;
                    return true;
                }
                false
            }
            DefHandle::KeyFrame { prop_idx, kf_idx } => {
                let interp_lookup = match (property, value) {
                    (PROP_KEYFRAME_INTERP_ID, BorrowedValue::Id(crate::id::ObjectRef::Id(cid))) => {
                        match self.def_map.get(&cid) {
                            Some(&DefHandle::Interpolator(i)) => Some(i),
                            _ => None,
                        }
                    }
                    (PROP_KEYFRAME_INTERP_ID, BorrowedValue::Unsigned(idx)) => Some(idx),
                    _ => None,
                };
                let Some(kf) = self
                    .keyed_properties
                    .get_mut(prop_idx)
                    .and_then(|p| p.raw_frames.get_mut(kf_idx))
                else {
                    return false;
                };
                match (property, value) {
                    (PROP_KEYFRAME_FRAME, BorrowedValue::Unsigned(f)) => kf.frame = f,
                    (PROP_KEYFRAME_INTERP_TYPE, BorrowedValue::Unsigned(t)) => {
                        kf.interp_type = t as u8;
                    }
                    (PROP_KEYFRAME_INTERP_ID, _) => {
                        if let Some(i) = interp_lookup {
                            kf.interp_id = i;
                        }
                    }
                    (PROP_KEYFRAME_DOUBLE_VALUE, BorrowedValue::Number(v)) => kf.f32_val = v,
                    (PROP_KEYFRAME_COLOR_VALUE, BorrowedValue::Color(c)) => kf.u32_val = c,
                    (
                        PROP_KEYFRAME_ID_VALUE | PROP_KEYFRAME_UINT_VALUE,
                        BorrowedValue::Unsigned(u),
                    ) => {
                        kf.u32_val = u;
                    }
                    (PROP_KEYFRAME_BOOL_VALUE, BorrowedValue::Bool(b)) => kf.bool_val = b,
                    (PROP_KEYFRAME_HAPTIC_DURATION_MS, BorrowedValue::Unsigned(d)) => {
                        kf.haptic_duration_ms = d;
                    }
                    (PROP_KEYFRAME_HAPTIC_INTENSITY, BorrowedValue::Number(v)) => {
                        kf.haptic_intensity = v;
                    }
                    _ => return false,
                }
                true
            }
            DefHandle::Interpolator(i) => {
                let Some(interp) = self.interpolators.get_mut(i as usize) else {
                    return false;
                };
                match (interp, property, value) {
                    (
                        InterpolatorDef::CubicEase { x1, .. }
                        | InterpolatorDef::CubicValue { x1, .. },
                        PROP_CUBIC_X1,
                        BorrowedValue::Number(v),
                    ) => *x1 = v,
                    (
                        InterpolatorDef::CubicEase { y1, .. }
                        | InterpolatorDef::CubicValue { y1, .. },
                        PROP_CUBIC_Y1,
                        BorrowedValue::Number(v),
                    ) => *y1 = v,
                    (
                        InterpolatorDef::CubicEase { x2, .. }
                        | InterpolatorDef::CubicValue { x2, .. },
                        PROP_CUBIC_X2,
                        BorrowedValue::Number(v),
                    ) => *x2 = v,
                    (
                        InterpolatorDef::CubicEase { y2, .. }
                        | InterpolatorDef::CubicValue { y2, .. },
                        PROP_CUBIC_Y2,
                        BorrowedValue::Number(v),
                    ) => *y2 = v,
                    (
                        InterpolatorDef::Elastic { easing, .. },
                        PROP_ELASTIC_EASING,
                        BorrowedValue::Unsigned(v),
                    ) => *easing = v as u8,
                    (
                        InterpolatorDef::Elastic { amplitude, .. },
                        PROP_ELASTIC_AMPLITUDE,
                        BorrowedValue::Number(v),
                    ) => *amplitude = v,
                    (
                        InterpolatorDef::Elastic { period, .. },
                        PROP_ELASTIC_PERIOD,
                        BorrowedValue::Number(v),
                    ) => *period = v,
                    (
                        InterpolatorDef::Spring { bounce, .. },
                        PROP_SPRING_BOUNCE,
                        BorrowedValue::Number(v),
                    ) => *bounce = v,
                    (
                        InterpolatorDef::Spring { stiffness, .. },
                        PROP_SPRING_STIFFNESS,
                        BorrowedValue::Number(v),
                    ) => *stiffness = v,
                    (
                        InterpolatorDef::Spring { damping, .. },
                        PROP_SPRING_DAMPING,
                        BorrowedValue::Number(v),
                    ) => *damping = v,
                    (
                        InterpolatorDef::Spring { mass, .. },
                        PROP_SPRING_MASS,
                        BorrowedValue::Number(v),
                    ) => *mass = v,
                    _ => return false,
                }
                true
            }
            DefHandle::Follow(anim_idx) => {
                let Some(follow) = self
                    .animations
                    .get_mut(anim_idx)
                    .and_then(|a| a.follow.as_mut())
                else {
                    return false;
                };
                match (property, value) {
                    (PROP_FOLLOW_AXIS, BorrowedValue::Unsigned(v)) => follow.axis = v as u8,
                    (PROP_FOLLOW_RANGE_UNIT, BorrowedValue::Unsigned(v)) => {
                        follow.range_unit = v as u8;
                    }
                    (PROP_FOLLOW_RANGE_START, BorrowedValue::Number(v)) => follow.range_start = v,
                    (PROP_FOLLOW_RANGE_END, BorrowedValue::Number(v)) => follow.range_end = v,
                    _ => return false,
                }
                true
            }
            DefHandle::StateMachine(sm_idx) => {
                let Some(sm) = self.state_machines.get_mut(sm_idx) else {
                    return false;
                };
                match (property, value) {
                    (PROP_ANIM_NAME | PROP_SM_COMPONENT_NAME, BorrowedValue::Text(s)) => {
                        sm.name.clear();
                        sm.name.push_str(s);
                        true
                    }
                    _ => false,
                }
            }
            DefHandle::SmInput { sm_idx, input_idx } => {
                let Some(inp) = self
                    .state_machines
                    .get_mut(sm_idx)
                    .and_then(|sm| sm.inputs.get_mut(input_idx))
                else {
                    return false;
                };
                match (property, value) {
                    (PROP_SM_COMPONENT_NAME, BorrowedValue::Text(s)) => {
                        inp.name.clear();
                        inp.name.push_str(s);
                    }
                    (PROP_SM_BOOL_VALUE, BorrowedValue::Bool(v)) => {
                        inp.default = SmInputKind::Bool(v);
                    }
                    (PROP_SM_NUMBER_VALUE, BorrowedValue::Number(v)) => {
                        inp.default = SmInputKind::Number(v);
                    }
                    _ => return false,
                }
                true
            }
            DefHandle::SmLayer { layer_idx } => {
                let Some(layer) = self.sm_layers.get_mut(layer_idx) else {
                    return false;
                };
                match (property, value) {
                    (PROP_SM_COMPONENT_NAME, BorrowedValue::Text(s)) => {
                        layer.name.clear();
                        layer.name.push_str(s);
                    }
                    (PROP_SM_LAYER_BLEND_MODE, BorrowedValue::Unsigned(v)) => {
                        layer.blend_mode = v as u8;
                    }
                    (PROP_SM_LAYER_MIX_VALUE, BorrowedValue::Number(v)) => {
                        if !v.is_finite() {
                            return false;
                        }
                        layer.mix_value = v;
                    }
                    (
                        PROP_SM_LAYER_MIX_INPUT_ID,
                        BorrowedValue::Id(crate::id::ObjectRef::Id(cid)),
                    ) => {
                        layer.mix_input_cmd_id = cid;
                        layer.mix_input_idx = None;
                    }
                    (PROP_SM_LAYER_MIX_INPUT_ID, BorrowedValue::Unsigned(idx)) => {
                        layer.mix_input_cmd_id = 0;
                        layer.mix_input_idx = if idx == u32::MAX {
                            None
                        } else {
                            Some(idx as usize)
                        };
                    }
                    _ => return false,
                }
                true
            }
            DefHandle::SmState { state_idx } => {
                if property == PROP_ANIM_STATE_ANIMATION_ID {
                    let resolved = match value {
                        BorrowedValue::Id(crate::id::ObjectRef::Id(cid)) => {
                            match self.def_map.get(&cid) {
                                Some(&DefHandle::Animation(aidx)) => Some(aidx as u32),
                                _ => None,
                            }
                        }
                        BorrowedValue::Unsigned(aidx) => Some(aidx),
                        _ => None,
                    };
                    if let Some(aidx) = resolved
                        && let Some(st) = self.sm_states.get_mut(state_idx)
                    {
                        st.kind = SmStateKind::Animation(aidx);
                        return true;
                    }
                    return false;
                }
                let Some(st) = self.sm_states.get_mut(state_idx) else {
                    return false;
                };
                match (property, value) {
                    (PROP_ADVANCEABLE_STATE_SPEED, BorrowedValue::Number(v)) => {
                        if !v.is_finite() {
                            return false;
                        }
                        st.speed = v;
                        true
                    }
                    (PROP_LAYER_STATE_FLAGS, BorrowedValue::Unsigned(f)) => {
                        st.flags = f;
                        true
                    }
                    (
                        PROP_BLEND_STATE_1D_INPUT_ID,
                        BorrowedValue::Id(crate::id::ObjectRef::Id(cid)),
                    ) => {
                        if let SmStateKind::Blend1D {
                            input_cmd_id,
                            input_idx,
                            ..
                        } = &mut st.kind
                        {
                            *input_cmd_id = cid;
                            *input_idx = None;
                            true
                        } else {
                            false
                        }
                    }
                    (PROP_BLEND_STATE_1D_INPUT_ID, BorrowedValue::Unsigned(idx)) => {
                        if let SmStateKind::Blend1D {
                            input_cmd_id,
                            input_idx,
                            ..
                        } = &mut st.kind
                        {
                            *input_cmd_id = 0;
                            *input_idx = if idx == u32::MAX {
                                None
                            } else {
                                Some(idx as usize)
                            };
                            true
                        } else {
                            false
                        }
                    }
                    _ => false,
                }
            }
            DefHandle::BlendAnim1D {
                state_idx,
                anim_slot,
            } => {
                let anim_lookup = match (property, value) {
                    (
                        PROP_BLEND_ANIM_ANIMATION_ID,
                        BorrowedValue::Id(crate::id::ObjectRef::Id(cid)),
                    ) => match self.def_map.get(&cid) {
                        Some(&DefHandle::Animation(aidx)) => Some((cid, aidx as u32)),
                        _ => Some((cid, u32::MAX)),
                    },
                    (PROP_BLEND_ANIM_ANIMATION_ID, BorrowedValue::Unsigned(aidx)) => {
                        Some((0, aidx))
                    }
                    _ => None,
                };
                let Some(st) = self.sm_states.get_mut(state_idx) else {
                    return false;
                };
                let SmStateKind::Blend1D { anims, .. } = &mut st.kind else {
                    return false;
                };
                let Some(ba) = anims.get_mut(anim_slot) else {
                    return false;
                };
                match (property, value) {
                    (PROP_BLEND_ANIM_ANIMATION_ID, _) => {
                        if let Some((cid, aidx)) = anim_lookup {
                            ba.anim_cmd_id = cid;
                            ba.anim_idx = aidx;
                            true
                        } else {
                            false
                        }
                    }
                    (PROP_BLEND_ANIM_1D_VALUE, BorrowedValue::Number(v)) => {
                        if !v.is_finite() {
                            return false;
                        }
                        ba.value = v;
                        true
                    }
                    _ => false,
                }
            }
            DefHandle::BlendAnimDirect {
                state_idx,
                anim_slot,
            } => {
                let anim_lookup = match (property, value) {
                    (
                        PROP_BLEND_ANIM_ANIMATION_ID,
                        BorrowedValue::Id(crate::id::ObjectRef::Id(cid)),
                    ) => match self.def_map.get(&cid) {
                        Some(&DefHandle::Animation(aidx)) => Some((cid, aidx as u32)),
                        _ => Some((cid, u32::MAX)),
                    },
                    (PROP_BLEND_ANIM_ANIMATION_ID, BorrowedValue::Unsigned(aidx)) => {
                        Some((0, aidx))
                    }
                    _ => None,
                };
                let Some(st) = self.sm_states.get_mut(state_idx) else {
                    return false;
                };
                let SmStateKind::BlendDirect { anims } = &mut st.kind else {
                    return false;
                };
                let Some(ba) = anims.get_mut(anim_slot) else {
                    return false;
                };
                match (property, value) {
                    (PROP_BLEND_ANIM_ANIMATION_ID, _) => {
                        if let Some((cid, aidx)) = anim_lookup {
                            ba.anim_cmd_id = cid;
                            ba.anim_idx = aidx;
                            true
                        } else {
                            false
                        }
                    }
                    (
                        PROP_BLEND_ANIM_DIRECT_INPUT_ID,
                        BorrowedValue::Id(crate::id::ObjectRef::Id(cid)),
                    ) => {
                        ba.input_cmd_id = cid;
                        ba.input_idx = None;
                        true
                    }
                    (PROP_BLEND_ANIM_DIRECT_INPUT_ID, BorrowedValue::Unsigned(idx)) => {
                        ba.input_cmd_id = 0;
                        ba.input_idx = if idx == u32::MAX {
                            None
                        } else {
                            Some(idx as usize)
                        };
                        true
                    }
                    (PROP_BLEND_ANIM_DIRECT_MIX_VALUE, BorrowedValue::Number(v)) => {
                        if !v.is_finite() {
                            return false;
                        }
                        ba.mix_value = v;
                        true
                    }
                    (PROP_BLEND_ANIM_DIRECT_SOURCE, BorrowedValue::Unsigned(s)) => {
                        ba.source = s as u8;
                        true
                    }
                    _ => false,
                }
            }
            DefHandle::SmTransition(tr_idx) => {
                let interp_lookup = match (property, value) {
                    (
                        PROP_TRANSITION_INTERP_ID,
                        BorrowedValue::Id(crate::id::ObjectRef::Id(cid)),
                    ) => match self.def_map.get(&cid) {
                        Some(&DefHandle::Interpolator(i)) => Some(i),
                        _ => None,
                    },
                    (PROP_TRANSITION_INTERP_ID, BorrowedValue::Unsigned(idx)) => Some(idx),
                    _ => None,
                };
                let Some(tr) = self.sm_transitions.get_mut(tr_idx) else {
                    return false;
                };
                match (property, value) {
                    (
                        PROP_TRANSITION_STATE_TO_ID,
                        BorrowedValue::Id(crate::id::ObjectRef::Id(cid)),
                    ) => {
                        tr.state_to_cmd_id = cid;
                        tr.state_to_idx = None;
                    }
                    (PROP_TRANSITION_STATE_TO_ID, BorrowedValue::Unsigned(idx)) => {
                        tr.state_to_idx = Some(idx as usize);
                    }
                    (PROP_TRANSITION_FLAGS, BorrowedValue::Unsigned(f)) => tr.flags = f,
                    (PROP_TRANSITION_DURATION, BorrowedValue::Unsigned(d)) => tr.duration_ms = d,
                    (PROP_TRANSITION_EXIT_TIME, BorrowedValue::Unsigned(e)) => tr.exit_time = e,
                    (PROP_TRANSITION_INTERP_TYPE, BorrowedValue::Unsigned(t)) => {
                        tr.interp_type = t as u8;
                    }
                    (PROP_TRANSITION_INTERP_ID, _) => {
                        if let Some(i) = interp_lookup {
                            tr.interp_id = i;
                        }
                    }
                    (PROP_TRANSITION_IS_HOLD, BorrowedValue::Bool(h)) => {
                        tr.is_hold = h;
                    }
                    (PROP_STATE_TRANSITION_RANDOM_WEIGHT, BorrowedValue::Unsigned(w)) => {
                        tr.random_weight = w;
                    }
                    _ => return false,
                }
                true
            }
            DefHandle::SmCondition(cond_idx) => {
                let Some(cond) = self.sm_conditions.get_mut(cond_idx) else {
                    return false;
                };
                match (property, value) {
                    (PROP_CONDITION_INPUT_ID, BorrowedValue::Id(crate::id::ObjectRef::Id(cid))) => {
                        cond.input_cmd_id = cid;
                        cond.input_idx = None;
                    }
                    (PROP_CONDITION_INPUT_ID, BorrowedValue::Unsigned(idx)) => {
                        cond.input_idx = Some(idx as usize);
                    }
                    (PROP_CONDITION_OP, BorrowedValue::Unsigned(op)) => cond.op = op as u8,
                    (PROP_CONDITION_NUMBER_VALUE, BorrowedValue::Number(v)) => cond.rhs = v,
                    _ => return false,
                }
                true
            }
            DefHandle::Event(ev_idx) => {
                if property == PROP_EVENT_NAME
                    && let BorrowedValue::Text(s) = value
                    && let Some(ev) = self.events.get_mut(ev_idx)
                {
                    ev.name.clear();
                    ev.name.push_str(s);
                    return true;
                }
                false
            }
            DefHandle::FireEvent(fe_idx) => {
                let resolved_ev = match (property, value) {
                    (PROP_FIRE_EVENT_ID, BorrowedValue::Id(crate::id::ObjectRef::Id(cid))) => {
                        Some((cid, self.resolve_event_def(cid)))
                    }
                    _ => None,
                };
                let Some(fe) = self.sm_fire_events.get_mut(fe_idx) else {
                    return false;
                };
                if let Some((cid, ev_idx)) = resolved_ev {
                    fe.event_cmd_id = cid;
                    fe.event_idx = ev_idx;
                    return true;
                }
                match (property, value) {
                    (PROP_FIRE_EVENT_ID, BorrowedValue::Unsigned(idx)) => {
                        fe.event_idx = Some(idx as usize);
                        true
                    }
                    (PROP_FIRE_EVENT_OCCURS, BorrowedValue::Unsigned(occ)) => {
                        fe.occurs = occ as u8;
                        true
                    }
                    _ => false,
                }
            }
        }
    }

    fn compile_animation(&mut self, anim_idx: usize) {
        let Some(anim) = self.animations.get(anim_idx) else {
            return;
        };
        if anim.compiled {
            return;
        }
        let ko_ids = anim.keyed_objects.clone();
        let mut tracks = Vec::new();
        let mut kf_frames = Vec::new();
        let mut kf_interp_type = Vec::new();
        let mut kf_interp_id = Vec::new();
        let mut kf_f32 = Vec::new();
        let mut kf_u32 = Vec::new();
        let mut kf_bool = Vec::new();
        let mut kf_haptic_duration_ms = Vec::new();
        let mut kf_haptic_intensity = Vec::new();
        let mut has_haptic_tracks = false;
        let mut has_visibility_tracks = false;

        for ko_idx in ko_ids {
            let Some(ko) = self.keyed_objects.get(ko_idx) else {
                continue;
            };
            let slot = ko.slot;
            for &kp_idx in &ko.properties {
                let Some(kp) = self.keyed_properties.get(kp_idx) else {
                    continue;
                };
                if kp.raw_frames.is_empty() {
                    continue;
                }
                let mut sorted = kp.raw_frames.clone();
                crate::compact_sort::sort_by_key(&mut sorted, |k| k.frame);
                let start = kf_frames.len() as u32;
                for kf in sorted {
                    kf_frames.push(kf.frame);
                    kf_interp_type.push(kf.interp_type);
                    kf_interp_id.push(kf.interp_id);
                    kf_f32.push(kf.f32_val);
                    kf_u32.push(kf.u32_val);
                    kf_bool.push(kf.bool_val);
                    kf_haptic_duration_ms.push(kf.haptic_duration_ms);
                    kf_haptic_intensity.push(kf.haptic_intensity);
                }
                let end = kf_frames.len() as u32;
                if kp.kind == TrackKind::Haptic {
                    has_haptic_tracks = true;
                }
                if matches!(
                    kp.property_key,
                    css_keys::DISPLAY | css_keys::VISIBILITY | PROP_DRAWABLE_FLAGS
                ) {
                    has_visibility_tracks = true;
                }
                tracks.push(TrackDef {
                    slot,
                    property_key: kp.property_key,
                    kind: kp.kind,
                    range: start..end,
                });
            }
        }

        if let Some(anim) = self.animations.get_mut(anim_idx) {
            anim.tracks = tracks;
            anim.kf_frames = kf_frames;
            anim.kf_interp_type = kf_interp_type;
            anim.kf_interp_id = kf_interp_id;
            anim.kf_f32 = kf_f32;
            anim.kf_u32 = kf_u32;
            anim.kf_bool = kf_bool;
            anim.kf_haptic_duration_ms = kf_haptic_duration_ms;
            anim.kf_haptic_intensity = kf_haptic_intensity;
            anim.has_haptic_tracks = has_haptic_tracks;
            anim.has_visibility_tracks = has_visibility_tracks;
            anim.compiled = true;
        }
    }

    fn compile_state_machine(&mut self, sm_idx: usize) {
        let Some(sm) = self.state_machines.get(sm_idx) else {
            return;
        };
        if sm.compiled {
            return;
        }
        let layers = sm.layers.clone();
        let inputs: Vec<CommandId> = sm.inputs.iter().map(|i| i.cmd_id).collect();
        let mut anims_to_compile = Vec::new();

        for &layer_idx in &layers {
            if let Some(layer_def) = self.sm_layers.get_mut(layer_idx)
                && layer_def.mix_input_idx.is_none()
                && layer_def.mix_input_cmd_id != 0
            {
                layer_def.mix_input_idx = inputs
                    .iter()
                    .position(|&cid| cid == layer_def.mix_input_cmd_id);
            }
            let Some(layer_states) = self.sm_layers.get(layer_idx).map(|l| l.states.clone()) else {
                continue;
            };
            let mut layer_has_holds = false;
            for &state_idx in &layer_states {
                if let Some(st) = self.sm_states.get_mut(state_idx) {
                    match &mut st.kind {
                        SmStateKind::Animation(aidx) => {
                            if *aidx != u32::MAX {
                                anims_to_compile.push(*aidx as usize);
                            }
                        }
                        SmStateKind::Blend1D {
                            input_cmd_id,
                            input_idx,
                            anims,
                        } => {
                            if input_idx.is_none() && *input_cmd_id != 0 {
                                *input_idx = inputs.iter().position(|&cid| cid == *input_cmd_id);
                            }
                            for ba in anims.iter_mut() {
                                if ba.anim_idx == u32::MAX
                                    && ba.anim_cmd_id != 0
                                    && let Some(&DefHandle::Animation(aidx)) =
                                        self.def_map.get(&ba.anim_cmd_id)
                                {
                                    ba.anim_idx = aidx as u32;
                                }
                                if ba.anim_idx != u32::MAX {
                                    anims_to_compile.push(ba.anim_idx as usize);
                                }
                            }
                            crate::compact_sort::sort_by(anims, |a, b| a.value.total_cmp(&b.value));
                        }
                        SmStateKind::BlendDirect { anims } => {
                            for ba in anims.iter_mut() {
                                if ba.anim_idx == u32::MAX
                                    && ba.anim_cmd_id != 0
                                    && let Some(&DefHandle::Animation(aidx)) =
                                        self.def_map.get(&ba.anim_cmd_id)
                                {
                                    ba.anim_idx = aidx as u32;
                                }
                                if ba.input_idx.is_none() && ba.input_cmd_id != 0 {
                                    ba.input_idx =
                                        inputs.iter().position(|&cid| cid == ba.input_cmd_id);
                                }
                                if ba.anim_idx != u32::MAX {
                                    anims_to_compile.push(ba.anim_idx as usize);
                                }
                            }
                        }
                        SmStateKind::Entry | SmStateKind::Any | SmStateKind::Exit => {}
                    }
                    let state_fires = st.fire_events.clone();
                    for fe_idx in state_fires {
                        let cmd_id = self
                            .sm_fire_events
                            .get(fe_idx)
                            .map(|f| f.event_cmd_id)
                            .unwrap_or(0);
                        if cmd_id != 0 {
                            let resolved = self.resolve_event_def(cmd_id);
                            if let Some(fe) = self.sm_fire_events.get_mut(fe_idx)
                                && fe.event_idx.is_none()
                            {
                                fe.event_idx = resolved;
                            }
                        }
                    }
                    let trans = self
                        .sm_states
                        .get(state_idx)
                        .map(|s| s.transitions.clone())
                        .unwrap_or_default();
                    for tr_idx in trans {
                        if let Some(tr) = self.sm_transitions.get_mut(tr_idx) {
                            if tr.is_hold {
                                layer_has_holds = true;
                            }
                            if tr.state_to_idx.is_none() && tr.state_to_cmd_id != 0 {
                                tr.state_to_idx = layer_states.iter().copied().find(|&sid| {
                                    self.sm_states
                                        .get(sid)
                                        .is_some_and(|s| s.cmd_id == tr.state_to_cmd_id)
                                });
                            } else if let Some(local_idx) = tr.state_to_idx
                                && tr.state_to_cmd_id == 0
                                && local_idx < layer_states.len()
                            {
                                tr.state_to_idx = Some(layer_states[local_idx]);
                            }
                            let tr_fires = tr.fire_events.clone();
                            let conds = tr.conditions.clone();
                            for cidx in conds {
                                if let Some(cond) = self.sm_conditions.get_mut(cidx)
                                    && cond.input_idx.is_none()
                                    && cond.input_cmd_id != 0
                                {
                                    cond.input_idx =
                                        inputs.iter().position(|&cid| cid == cond.input_cmd_id);
                                }
                            }
                            for fe_idx in tr_fires {
                                let cmd_id = self
                                    .sm_fire_events
                                    .get(fe_idx)
                                    .map(|f| f.event_cmd_id)
                                    .unwrap_or(0);
                                if cmd_id != 0 {
                                    let resolved = self.resolve_event_def(cmd_id);
                                    if let Some(fe) = self.sm_fire_events.get_mut(fe_idx)
                                        && fe.event_idx.is_none()
                                    {
                                        fe.event_idx = resolved;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if let Some(layer_def) = self.sm_layers.get_mut(layer_idx) {
                layer_def.has_holds = layer_has_holds;
            }
        }
        for aidx in anims_to_compile {
            self.compile_animation(aidx);
        }
        if let Some(sm) = self.state_machines.get_mut(sm_idx) {
            sm.compiled = true;
        }
    }

    /// Evaluate a `LinearAnimation` definition at an explicit timestamp (`time_sec`),
    /// emitting all keyed property writes into `out` without modifying active motion state.
    pub fn apply_linear_animation_at(
        &mut self,
        def_id: CommandId,
        targets: &[Option<NodeIdx>],
        time_sec: f32,
        out: &mut Vec<PropertyWrite>,
    ) -> bool {
        let Some(&DefHandle::Animation(anim_idx)) = self.def_map.get(&def_id) else {
            return false;
        };
        self.compile_animation(anim_idx);
        let Some(anim) = self.animations.get(anim_idx) else {
            return false;
        };
        let t = if time_sec.is_finite() {
            time_sec.max(0.0)
        } else {
            0.0
        };
        eval_animation_tracks(anim, &self.interpolators, targets, t, out);
        true
    }

    /// Start playing a `LinearAnimation` or `StateMachine` definition under `motion_id`.
    pub fn play(
        &mut self,
        motion_id: CommandId,
        def_id: CommandId,
        targets: Vec<Option<NodeIdx>>,
        exit_element: Option<NodeIdx>,
    ) -> bool {
        self.play_with_events(motion_id, def_id, targets, Vec::new(), exit_element)
    }

    pub fn play_with_events(
        &mut self,
        motion_id: CommandId,
        def_id: CommandId,
        targets: Vec<Option<NodeIdx>>,
        event_targets: Vec<Option<usize>>,
        exit_element: Option<NodeIdx>,
    ) -> bool {
        let Some(&handle) = self.def_map.get(&def_id) else {
            return false;
        };
        let kind = match handle {
            DefHandle::Animation(def_idx) => {
                self.compile_animation(def_idx);
                let (start, end, speed) =
                    self.animations.get(def_idx).map_or((0.0, 0.0, 1.0), |a| {
                        (a.start_seconds(), a.end_seconds(), a.speed)
                    });
                PlayingKind::Animation {
                    def_idx,
                    time: if speed < 0.0 { end } else { start },
                    direction: if speed < 0.0 { -1.0 } else { 1.0 },
                    started: false,
                    finished: false,
                    exit_element,
                    haptic_owners: Vec::new(),
                }
            }
            DefHandle::StateMachine(def_idx) => {
                self.compile_state_machine(def_idx);
                let Some(sm) = self.state_machines.get(def_idx) else {
                    return false;
                };
                let inputs = sm
                    .inputs
                    .iter()
                    .map(|i| match i.default {
                        SmInputKind::Bool(b) => SmInputValue::Bool(b),
                        SmInputKind::Number(n) => SmInputValue::Number(n),
                        SmInputKind::Trigger => SmInputValue::Trigger(false),
                    })
                    .collect();
                let layers = sm
                    .layers
                    .iter()
                    .map(|&layer_idx| {
                        let entry = self.sm_layers.get(layer_idx).and_then(|l| {
                            l.states.iter().copied().find(|&sid| {
                                self.sm_states.get(sid).is_some_and(|s| s.kind.is_entry())
                            })
                        });
                        SmLayerRuntime {
                            layer_idx,
                            current_state: entry,
                            state_time: 0.0,
                            blend_times: Vec::new(),
                            from_state: None,
                            from_blend_times: Vec::new(),
                            mix_elapsed: 0.0,
                            mix_duration: 0.0,
                            mix_interp_type: 1,
                            mix_interp_id: u32::MAX,
                            owes_pose: false,
                            haptic_owners: Vec::new(),
                        }
                    })
                    .collect();
                PlayingKind::StateMachine {
                    def_idx,
                    inputs,
                    layers,
                    started: false,
                }
            }
            _ => return false,
        };

        let slot = self.playing.len();
        let seed = motion_id ^ 0x9E37_79B9_7F4A_7C15;
        let rng_state = if seed == 0 { 1 } else { seed };
        self.playing.push(PlayingMotion {
            alive: true,
            asleep: false,
            motion_id,
            rng_state,
            targets,
            event_targets,
            trailing_haptic_owners: Vec::new(),
            kind,
        });
        self.motion_map.insert(motion_id, slot);
        true
    }

    /// Start an `AnimationFollow` motion bound to `source`.
    pub fn play_follow(
        &mut self,
        motion_id: CommandId,
        def_id: CommandId,
        targets: Vec<Option<NodeIdx>>,
        source: Option<NodeIdx>,
    ) -> bool {
        let Some(&DefHandle::Animation(def_idx)) = self.def_map.get(&def_id) else {
            return false;
        };
        self.compile_animation(def_idx);
        let slot = self.playing.len();
        let seed = motion_id ^ 0x9E37_79B9_7F4A_7C15;
        let rng_state = if seed == 0 { 1 } else { seed };
        self.playing.push(PlayingMotion {
            alive: true,
            asleep: false,
            motion_id,
            rng_state,
            targets,
            event_targets: Vec::new(),
            trailing_haptic_owners: Vec::new(),
            kind: PlayingKind::Follow {
                def_idx,
                source,
                needs_reset: source.is_none(),
                last_time: None,
                haptic_owners: Vec::new(),
            },
        });
        self.motion_map.insert(motion_id, slot);
        true
    }

    pub fn bind_source(
        &mut self,
        motion_id: CommandId,
        source: Option<NodeIdx>,
        haptics: &mut HapticQueue,
    ) -> bool {
        let Some(&slot) = self.motion_map.get(&motion_id) else {
            return false;
        };
        if let Some(m) = self.playing.get_mut(slot)
            && m.alive
            && let PlayingKind::Follow {
                source: s,
                needs_reset,
                last_time,
                haptic_owners,
                ..
            } = &mut m.kind
        {
            if *s != source {
                for entry in haptic_owners.drain(..) {
                    haptics.stop_owner(entry.owner_id);
                }
                for entry in m.trailing_haptic_owners.drain(..) {
                    haptics.stop_owner(entry.owner_id);
                }
                *last_time = None;
            }
            *s = source;
            if source.is_none() {
                *needs_reset = true;
            }
            return true;
        }
        false
    }

    /// Unbind any `Follow` motion whose source node was dropped from `tree` and
    /// schedule a one-shot reset back to progress `0.0`.
    pub fn unbind_dead_follow_sources(
        &mut self,
        tree: &crate::tree::TreeTable,
        haptics: &mut HapticQueue,
    ) {
        for m in &mut self.playing {
            if !m.alive {
                continue;
            }
            if let PlayingKind::Follow {
                source,
                needs_reset,
                last_time,
                haptic_owners,
                ..
            } = &mut m.kind
                && let Some(src) = *source
                && !tree.is_idx_alive(src)
            {
                *source = None;
                *needs_reset = true;
                *last_time = None;
                for entry in haptic_owners.drain(..) {
                    haptics.stop_owner(entry.owner_id);
                }
                for entry in m.trailing_haptic_owners.drain(..) {
                    haptics.stop_owner(entry.owner_id);
                }
            }
        }
    }

    /// Stop active haptic owners and clear the scrubbing cursor on any `Follow`
    /// motion whose source node (or any ancestor) is dead or `ASLEEP`, so waking
    /// after progress changed while asleep silently reanchors instead of emitting
    /// phantom pulses.
    pub fn reset_asleep_follow_haptics(&mut self, tree: &TreeTable, haptics: &mut HapticQueue) {
        for m in &mut self.playing {
            if !m.alive {
                continue;
            }
            if let PlayingKind::Follow {
                source: Some(src),
                last_time,
                haptic_owners,
                ..
            } = &mut m.kind
                && (!tree.is_idx_alive(*src)
                    || tree.any_in_ancestry_has_flag(*src, NodeFlags::ASLEEP))
            {
                *last_time = None;
                for entry in haptic_owners.drain(..) {
                    haptics.stop_owner(entry.owner_id);
                }
                for entry in m.trailing_haptic_owners.drain(..) {
                    haptics.stop_owner(entry.owner_id);
                }
            }
        }
    }

    pub fn set_motion_sleep(
        &mut self,
        motion_id: CommandId,
        asleep: bool,
        haptics: &mut HapticQueue,
    ) -> bool {
        let Some(&slot) = self.motion_map.get(&motion_id) else {
            return false;
        };
        if let Some(m) = self.playing.get_mut(slot)
            && m.alive
        {
            if asleep && !m.asleep {
                stop_motion_haptics(m, haptics);
            }
            m.asleep = asleep;
            return true;
        }
        false
    }

    pub fn end_motion(&mut self, motion_id: CommandId, haptics: &mut HapticQueue) -> bool {
        let Some(slot) = self.motion_map.remove(&motion_id) else {
            return false;
        };
        if let Some(m) = self.playing.get_mut(slot)
            && m.alive
        {
            stop_motion_haptics(m, haptics);
            m.alive = false;
            return true;
        }
        false
    }

    /// Stop any active or unexpired trailing haptic owners bound to `node` when
    /// `node` is dropped from the scene tree, and clear `node` from motion
    /// `targets` so recycled `NodeIdx` slots cannot inherit a dropped binding.
    ///
    /// If `node` is the leaving root of an in-flight exit animation (`alive == true`),
    /// stop all haptics owned by that exit motion and terminate it cleanly.
    pub fn stop_haptics_for_retired_node(&mut self, node: NodeIdx, haptics: &mut HapticQueue) {
        let Self {
            playing,
            motion_map,
            ..
        } = self;
        for m in playing {
            if !m.alive {
                continue;
            }
            for target_slot in &mut m.targets {
                if *target_slot == Some(node) {
                    *target_slot = None;
                }
            }
            let is_aborted_exit = matches!(
                m.kind,
                PlayingKind::Animation {
                    exit_element: Some(exit_node),
                    ..
                } if exit_node == node
            );
            if is_aborted_exit {
                stop_motion_haptics(m, haptics);
                m.alive = false;
                motion_map.remove(&m.motion_id);
                continue;
            }
            m.trailing_haptic_owners.retain(|entry| {
                if entry.owner_node == node {
                    haptics.stop_owner(entry.owner_id);
                    false
                } else {
                    true
                }
            });
            match &mut m.kind {
                PlayingKind::Animation { haptic_owners, .. } => {
                    haptic_owners.retain(|entry| {
                        if entry.owner_node == node {
                            haptics.stop_owner(entry.owner_id);
                            false
                        } else {
                            true
                        }
                    });
                }
                PlayingKind::StateMachine { layers, .. } => {
                    for layer in layers {
                        layer.haptic_owners.retain(|entry| {
                            if entry.owner_node == node {
                                haptics.stop_owner(entry.owner_id);
                                false
                            } else {
                                true
                            }
                        });
                    }
                }
                PlayingKind::Follow {
                    source,
                    needs_reset,
                    last_time,
                    haptic_owners,
                    ..
                } => {
                    if *source == Some(node) {
                        *source = None;
                        *needs_reset = true;
                        *last_time = None;
                        for entry in haptic_owners.drain(..) {
                            haptics.stop_owner(entry.owner_id);
                        }
                        for entry in m.trailing_haptic_owners.drain(..) {
                            haptics.stop_owner(entry.owner_id);
                        }
                    } else {
                        haptic_owners.retain(|entry| {
                            if entry.owner_node == node {
                                haptics.stop_owner(entry.owner_id);
                                false
                            } else {
                                true
                            }
                        });
                    }
                }
            }
        }
    }

    pub fn bind_slot(&mut self, motion_id: CommandId, slot_idx: u32, target: NodeIdx) -> bool {
        let Some(&slot) = self.motion_map.get(&motion_id) else {
            return false;
        };
        if let Some(m) = self.playing.get_mut(slot)
            && m.alive
        {
            let i = slot_idx as usize;
            if i >= m.targets.len() {
                m.targets.resize(i + 1, None);
            }
            m.targets[i] = Some(target);
            return true;
        }
        false
    }

    pub fn set_input(
        &mut self,
        motion_id: CommandId,
        input_cmd_id: CommandId,
        value: BorrowedValue<'_>,
    ) -> bool {
        let Some(&slot) = self.motion_map.get(&motion_id) else {
            return false;
        };
        let Some(m) = self.playing.get_mut(slot) else {
            return false;
        };
        if !m.alive {
            return false;
        }
        let PlayingKind::StateMachine {
            def_idx, inputs, ..
        } = &mut m.kind
        else {
            return false;
        };
        let Some(input_idx) = self
            .state_machines
            .get(*def_idx)
            .and_then(|sm| sm.inputs.iter().position(|i| i.cmd_id == input_cmd_id))
        else {
            return false;
        };
        match (inputs.get_mut(input_idx), value) {
            (Some(SmInputValue::Bool(b)), BorrowedValue::Bool(v)) => *b = v,
            (Some(SmInputValue::Number(n)), BorrowedValue::Number(v)) => *n = v,
            _ => return false,
        }
        true
    }

    pub fn fire_trigger(&mut self, motion_id: CommandId, input_cmd_id: CommandId) -> bool {
        let Some(&slot) = self.motion_map.get(&motion_id) else {
            return false;
        };
        let Some(m) = self.playing.get_mut(slot) else {
            return false;
        };
        if !m.alive {
            return false;
        }
        let PlayingKind::StateMachine {
            def_idx, inputs, ..
        } = &mut m.kind
        else {
            return false;
        };
        let Some(input_idx) = self
            .state_machines
            .get(*def_idx)
            .and_then(|sm| sm.inputs.iter().position(|i| i.cmd_id == input_cmd_id))
        else {
            return false;
        };
        if let Some(SmInputValue::Trigger(fired)) = inputs.get_mut(input_idx) {
            *fired = true;
            return true;
        }
        false
    }

    /// Set a named state machine bool/number input across active state machines
    /// (matching `NuxPlayerInputChange`). Returns `true` if any input matched.
    pub fn set_input_by_name(&mut self, name: &str, value: BorrowedValue<'_>) -> bool {
        let mut matched = false;
        for m in &mut self.playing {
            if !m.alive {
                continue;
            }
            let PlayingKind::StateMachine {
                def_idx, inputs, ..
            } = &mut m.kind
            else {
                continue;
            };
            let Some(input_idx) = self
                .state_machines
                .get(*def_idx)
                .and_then(|sm| sm.inputs.iter().position(|i| i.name == name))
            else {
                continue;
            };
            match (inputs.get_mut(input_idx), value) {
                (Some(SmInputValue::Bool(b)), BorrowedValue::Bool(v)) => {
                    *b = v;
                    matched = true;
                }
                (Some(SmInputValue::Number(n)), BorrowedValue::Number(v)) => {
                    *n = v;
                    matched = true;
                }
                _ => {}
            }
        }
        matched
    }

    /// Fire a named state machine trigger across active state machines.
    /// Returns `true` if any trigger matched.
    pub fn fire_trigger_by_name(&mut self, name: &str) -> bool {
        let mut matched = false;
        for m in &mut self.playing {
            if !m.alive {
                continue;
            }
            let PlayingKind::StateMachine {
                def_idx, inputs, ..
            } = &mut m.kind
            else {
                continue;
            };
            let Some(input_idx) = self
                .state_machines
                .get(*def_idx)
                .and_then(|sm| sm.inputs.iter().position(|i| i.name == name))
            else {
                continue;
            };
            if let Some(SmInputValue::Trigger(fired)) = inputs.get_mut(input_idx) {
                *fired = true;
                matched = true;
            }
        }
        matched
    }

    pub fn set_motion_bool(
        &mut self,
        motion_id: CommandId,
        name: &str,
        value: bool,
    ) -> Result<(), SmInputError> {
        let &slot = self
            .motion_map
            .get(&motion_id)
            .ok_or(SmInputError::NotFound)?;
        let m = self
            .playing
            .get_mut(slot)
            .filter(|m| m.alive)
            .ok_or(SmInputError::NotFound)?;
        let PlayingKind::StateMachine {
            def_idx, inputs, ..
        } = &mut m.kind
        else {
            return Err(SmInputError::NotFound);
        };
        let input_idx = self
            .state_machines
            .get(*def_idx)
            .and_then(|sm| sm.inputs.iter().position(|i| i.name == name))
            .ok_or(SmInputError::NotFound)?;
        match inputs.get_mut(input_idx) {
            Some(SmInputValue::Bool(b)) => {
                *b = value;
                Ok(())
            }
            Some(_) => Err(SmInputError::TypeMismatch),
            None => Err(SmInputError::NotFound),
        }
    }

    pub fn set_motion_number(
        &mut self,
        motion_id: CommandId,
        name: &str,
        value: f32,
    ) -> Result<(), SmInputError> {
        let &slot = self
            .motion_map
            .get(&motion_id)
            .ok_or(SmInputError::NotFound)?;
        let m = self
            .playing
            .get_mut(slot)
            .filter(|m| m.alive)
            .ok_or(SmInputError::NotFound)?;
        let PlayingKind::StateMachine {
            def_idx, inputs, ..
        } = &mut m.kind
        else {
            return Err(SmInputError::NotFound);
        };
        let input_idx = self
            .state_machines
            .get(*def_idx)
            .and_then(|sm| sm.inputs.iter().position(|i| i.name == name))
            .ok_or(SmInputError::NotFound)?;
        match inputs.get_mut(input_idx) {
            Some(SmInputValue::Number(n)) => {
                *n = value;
                Ok(())
            }
            Some(_) => Err(SmInputError::TypeMismatch),
            None => Err(SmInputError::NotFound),
        }
    }

    pub fn fire_motion_trigger(
        &mut self,
        motion_id: CommandId,
        name: &str,
    ) -> Result<(), SmInputError> {
        let &slot = self
            .motion_map
            .get(&motion_id)
            .ok_or(SmInputError::NotFound)?;
        let m = self
            .playing
            .get_mut(slot)
            .filter(|m| m.alive)
            .ok_or(SmInputError::NotFound)?;
        let PlayingKind::StateMachine {
            def_idx, inputs, ..
        } = &mut m.kind
        else {
            return Err(SmInputError::NotFound);
        };
        let input_idx = self
            .state_machines
            .get(*def_idx)
            .and_then(|sm| sm.inputs.iter().position(|i| i.name == name))
            .ok_or(SmInputError::NotFound)?;
        match inputs.get_mut(input_idx) {
            Some(SmInputValue::Trigger(fired)) => {
                *fired = true;
                Ok(())
            }
            Some(_) => Err(SmInputError::TypeMismatch),
            None => Err(SmInputError::NotFound),
        }
    }

    pub fn get_motion_bool(&self, motion_id: CommandId, name: &str) -> Result<bool, SmInputError> {
        let &slot = self
            .motion_map
            .get(&motion_id)
            .ok_or(SmInputError::NotFound)?;
        let m = self
            .playing
            .get(slot)
            .filter(|m| m.alive)
            .ok_or(SmInputError::NotFound)?;
        let PlayingKind::StateMachine {
            def_idx, inputs, ..
        } = &m.kind
        else {
            return Err(SmInputError::NotFound);
        };
        let input_idx = self
            .state_machines
            .get(*def_idx)
            .and_then(|sm| sm.inputs.iter().position(|i| i.name == name))
            .ok_or(SmInputError::NotFound)?;
        match inputs.get(input_idx) {
            Some(SmInputValue::Bool(b)) => Ok(*b),
            Some(_) => Err(SmInputError::TypeMismatch),
            None => Err(SmInputError::NotFound),
        }
    }

    pub fn get_motion_number(&self, motion_id: CommandId, name: &str) -> Result<f32, SmInputError> {
        let &slot = self
            .motion_map
            .get(&motion_id)
            .ok_or(SmInputError::NotFound)?;
        let m = self
            .playing
            .get(slot)
            .filter(|m| m.alive)
            .ok_or(SmInputError::NotFound)?;
        let PlayingKind::StateMachine {
            def_idx, inputs, ..
        } = &m.kind
        else {
            return Err(SmInputError::NotFound);
        };
        let input_idx = self
            .state_machines
            .get(*def_idx)
            .and_then(|sm| sm.inputs.iter().position(|i| i.name == name))
            .ok_or(SmInputError::NotFound)?;
        match inputs.get(input_idx) {
            Some(SmInputValue::Number(n)) => Ok(*n),
            Some(_) => Err(SmInputError::TypeMismatch),
            None => Err(SmInputError::NotFound),
        }
    }

    pub fn motion_input_count(&self, motion_id: CommandId) -> usize {
        let Some(&slot) = self.motion_map.get(&motion_id) else {
            return 0;
        };
        let Some(m) = self.playing.get(slot).filter(|m| m.alive) else {
            return 0;
        };
        let PlayingKind::StateMachine { def_idx, .. } = &m.kind else {
            return 0;
        };
        self.state_machines
            .get(*def_idx)
            .map_or(0, |sm| sm.inputs.len())
    }

    /// Return `(name, kind)` (`0=bool`, `1=number`, `2=trigger`) for input `index`.
    pub fn motion_input_at(&self, motion_id: CommandId, index: usize) -> Option<(&str, u8)> {
        let &slot = self.motion_map.get(&motion_id)?;
        let m = self.playing.get(slot).filter(|m| m.alive)?;
        let PlayingKind::StateMachine { def_idx, .. } = &m.kind else {
            return None;
        };
        let inp = self.state_machines.get(*def_idx)?.inputs.get(index)?;
        let kind = match inp.default {
            SmInputKind::Bool(_) => 0,
            SmInputKind::Number(_) => 1,
            SmInputKind::Trigger => 2,
        };
        Some((inp.name.as_str(), kind))
    }

    /// Start a standalone damped-spring property transition (Magic Move flight).
    pub fn start_spring_transition(&mut self, transition: SpringTransition) {
        if let Some(existing) = self
            .transitions
            .iter_mut()
            .find(|t| t.target == transition.target && t.property == transition.property)
        {
            *existing = transition;
        } else {
            self.transitions.push(transition);
        }
    }

    /// Advance all active motions and spring transitions by `dt` seconds.
    ///
    /// Emits resolved property writes into `out_writes` and any finished exit
    /// elements into `out_completed_exits` without allocating per frame.
    /// Re-evaluate active scroll-driven `Follow` animations without advancing
    /// any clocks, state machines, or timed transitions (used after synchronous
    /// keyboard avoidance updates scroll offsets or ranges at the end of a step).
    pub fn resample_scroll_follows<F>(
        &mut self,
        mut sample_follow_source: F,
        out_writes: &mut Vec<PropertyWrite>,
    ) where
        F: FnMut(NodeIdx, u8) -> Option<(f32, f32)>,
    {
        out_writes.clear();
        for inst in &mut self.playing {
            if !inst.alive || inst.asleep {
                continue;
            }
            let PlayingKind::Follow {
                def_idx,
                source: Some(src_node),
                last_time,
                ..
            } = &mut inst.kind
            else {
                continue;
            };
            let Some(anim) = self.animations.get(*def_idx) else {
                continue;
            };
            let follow = anim.follow.unwrap_or_default();
            if matches!(
                follow.axis,
                FOLLOW_AXIS_PRESENTATION | FOLLOW_AXIS_PRESENTATION_COVER
            ) {
                continue;
            }
            let Some((position, travel)) = sample_follow_source(*src_node, follow.axis) else {
                continue;
            };
            let sample = if follow.range_unit == 1 {
                if travel > 0.0 { position / travel } else { 0.0 }
            } else {
                position
            };
            let range = follow.range_end - follow.range_start;
            let progress = if range.abs() > 1e-6 {
                ((sample - follow.range_start) / range).clamp(0.0, 1.0)
            } else if sample >= follow.range_end {
                1.0
            } else {
                0.0
            };
            let eval_time = anim.start_seconds() + progress * anim.duration_seconds();
            *last_time = Some(eval_time);
            eval_animation_tracks(
                anim,
                &self.interpolators,
                &inst.targets,
                eval_time,
                out_writes,
            );
        }
    }

    pub fn advance<F>(
        &mut self,
        dt: f32,
        tree: &TreeTable,
        haptics: &mut HapticQueue,
        mut sample_follow_source: F,
        out_writes: &mut Vec<PropertyWrite>,
        out_completed_exits: &mut Vec<NodeIdx>,
    ) -> MotionAdvanceStats
    where
        F: FnMut(NodeIdx, u8) -> Option<(f32, f32)>,
    {
        out_writes.clear();
        out_completed_exits.clear();

        if self.playing.is_empty()
            && self.transitions.is_empty()
            && self.running_prop_transitions.is_empty()
        {
            return MotionAdvanceStats::default();
        }

        // Prune expired trailing haptic owners and stop any active/trailing owner
        // whose bound visibility host node became hidden, asleep, collapsed, or dead.
        let now_sec = haptics.clock_sec();
        for m in &mut self.playing {
            if !m.alive {
                continue;
            }
            m.trailing_haptic_owners.retain(|entry| {
                if entry.expires_at_sec <= now_sec {
                    false
                } else if !is_haptic_owner_visible(tree, entry.owner_node) {
                    haptics.stop_owner(entry.owner_id);
                    false
                } else {
                    true
                }
            });
            match &mut m.kind {
                PlayingKind::Animation { haptic_owners, .. }
                | PlayingKind::Follow { haptic_owners, .. } => {
                    haptic_owners.retain(|entry| {
                        if !is_haptic_owner_visible(tree, entry.owner_node) {
                            haptics.stop_owner(entry.owner_id);
                            false
                        } else {
                            true
                        }
                    });
                }
                PlayingKind::StateMachine { layers, .. } => {
                    for layer in layers {
                        layer.haptic_owners.retain(|entry| {
                            if !is_haptic_owner_visible(tree, entry.owner_node) {
                                haptics.stop_owner(entry.owner_id);
                                false
                            } else {
                                true
                            }
                        });
                    }
                }
            }
        }

        // 0. Tick running CSS PropertyTransitions BEFORE animations so keyed
        // animations override the transition while active (CSS Transitions 1).
        let mut pti = 0usize;
        while pti < self.running_prop_transitions.len() {
            let tr = &mut self.running_prop_transitions[pti];
            tr.elapsed += dt.max(0.0);
            let done = tr.is_done();
            let val = if done { tr.end } else { tr.current_value() };
            out_writes.push(PropertyWrite {
                target: tr.target,
                property: tr.property,
                value: val.into_motion_value(),
            });
            if done {
                let finished = self.running_prop_transitions.swap_remove(pti);
                if let Some(ev) = finished.end_event {
                    let still_active = self
                        .running_prop_transitions
                        .iter()
                        .any(|r| r.end_event.as_deref() == Some(ev.as_str()));
                    if !still_active {
                        self.reported_events.push(ev);
                    }
                }
            } else {
                pti += 1;
            }
        }

        let mut active_motions = 0usize;

        for mi in 0..self.playing.len() {
            if !self.playing[mi].alive || self.playing[mi].asleep {
                continue;
            }

            // Split borrow cleanly by temporarily taking the targets/kind via index access.
            let kind_tag = match &self.playing[mi].kind {
                PlayingKind::Animation { .. } => 0u8,
                PlayingKind::Follow { .. } => 1u8,
                PlayingKind::StateMachine { .. } => 2u8,
            };

            match kind_tag {
                0 => {
                    let (def_idx, eval_time, should_eval, still_active, completed_exit) = {
                        let PlayingMotion {
                            targets,
                            trailing_haptic_owners,
                            kind,
                            ..
                        } = &mut self.playing[mi];
                        let PlayingKind::Animation {
                            def_idx,
                            time,
                            direction,
                            started,
                            finished,
                            exit_element,
                            haptic_owners,
                        } = kind
                        else {
                            continue;
                        };
                        let Some(anim) = self.animations.get(*def_idx) else {
                            continue;
                        };
                        if *finished {
                            (*def_idx, *time, false, false, None)
                        } else {
                            let start = anim.start_seconds();
                            let end = anim.end_seconds();
                            let span = (end - start).max(0.0);
                            let entered_fresh = !*started;
                            *started = true;
                            let prev_time = *time;
                            let prev_dir = *direction;
                            let step_dt = dt.max(0.0);
                            let eff_speed = anim.speed.abs() * prev_dir;

                            let loop_next_time = if anim.loop_mode == LoopMode::Loop {
                                Some(step_loop_cursor_and_haptics(
                                    anim,
                                    targets,
                                    tree,
                                    haptics,
                                    haptic_owners,
                                    prev_time,
                                    prev_dir < 0.0,
                                    anim.speed.abs(),
                                    anim.has_haptic_tracks,
                                    false,
                                    step_dt,
                                    0.0,
                                    step_dt * 1000.0,
                                    entered_fresh,
                                ))
                            } else {
                                if anim.has_haptic_tracks {
                                    sweep_animation_haptics(
                                        anim,
                                        targets,
                                        tree,
                                        haptics,
                                        haptic_owners,
                                        prev_time,
                                        prev_dir,
                                        anim.speed.abs(),
                                        false,
                                        false,
                                        step_dt,
                                        0.0,
                                        step_dt * 1000.0,
                                        entered_fresh,
                                    );
                                }
                                None
                            };

                            let delta = step_dt * eff_speed;
                            *time += delta;
                            match anim.loop_mode {
                                LoopMode::OneShot => {
                                    if *direction >= 0.0 && *time >= end {
                                        *time = end;
                                        *finished = true;
                                    } else if *direction < 0.0 && *time <= start {
                                        *time = start;
                                        *finished = true;
                                    }
                                }
                                LoopMode::Loop => {
                                    if let Some(next_t) = loop_next_time {
                                        *time = next_t;
                                    }
                                }
                                LoopMode::PingPong => {
                                    if span > 0.0 {
                                        let mut cur = prev_time;
                                        let mut dir = prev_dir;
                                        let mut rem = step_dt * anim.speed.abs();
                                        for _ in 0..64 {
                                            if rem <= 1e-7 {
                                                break;
                                            }
                                            if dir >= 0.0 {
                                                let to_end = (end - cur).max(0.0);
                                                if rem <= to_end + 1e-6 {
                                                    cur = (cur + rem).min(end);
                                                    if (end - cur).abs() <= 1e-6 {
                                                        dir = -1.0;
                                                    }
                                                    break;
                                                }
                                                rem -= to_end;
                                                cur = end;
                                                dir = -1.0;
                                            } else {
                                                let to_start = (cur - start).max(0.0);
                                                if rem <= to_start + 1e-6 {
                                                    cur = (cur - rem).max(start);
                                                    if (cur - start).abs() <= 1e-6 {
                                                        dir = 1.0;
                                                    }
                                                    break;
                                                }
                                                rem -= to_start;
                                                cur = start;
                                                dir = 1.0;
                                            }
                                        }
                                        *time = cur;
                                        *direction = dir;
                                    } else {
                                        *time = start;
                                    }
                                }
                            }

                            if *finished {
                                for entry in haptic_owners.drain(..) {
                                    if let Some(expires_at_sec) =
                                        haptics.owner_expires_at(entry.owner_id)
                                    {
                                        trailing_haptic_owners.push(TrailingHapticOwner {
                                            owner_id: entry.owner_id,
                                            owner_node: entry.owner_node,
                                            expires_at_sec,
                                        });
                                    }
                                }
                            }

                            let exit = if *finished { exit_element.take() } else { None };
                            (*def_idx, *time, true, !*finished, exit)
                        }
                    };

                    if still_active {
                        active_motions = active_motions.saturating_add(1);
                    }
                    if should_eval && let Some(anim) = self.animations.get(def_idx) {
                        eval_animation_tracks(
                            anim,
                            &self.interpolators,
                            &self.playing[mi].targets,
                            eval_time,
                            out_writes,
                        );
                    }
                    if let Some(exit_node) = completed_exit {
                        self.playing[mi].alive = false;
                        self.motion_map.remove(&self.playing[mi].motion_id);
                        out_completed_exits.push(exit_node);
                    }
                }
                1 => {
                    let (def_idx, source, reset_now) = match &mut self.playing[mi].kind {
                        PlayingKind::Follow {
                            def_idx,
                            source,
                            needs_reset,
                            ..
                        } => {
                            let r = *needs_reset;
                            if source.is_none() {
                                *needs_reset = false;
                            }
                            (*def_idx, *source, r)
                        }
                        _ => continue,
                    };
                    let Some(anim) = self.animations.get(def_idx) else {
                        continue;
                    };
                    let follow = anim.follow.unwrap_or_default();
                    let (eval_time, from_live_source) = if let Some(src_node) = source {
                        let Some((position, travel)) = sample_follow_source(src_node, follow.axis)
                        else {
                            let PlayingMotion {
                                trailing_haptic_owners,
                                kind,
                                ..
                            } = &mut self.playing[mi];
                            if let PlayingKind::Follow {
                                last_time,
                                haptic_owners,
                                ..
                            } = kind
                            {
                                *last_time = None;
                                for entry in haptic_owners.drain(..) {
                                    haptics.stop_owner(entry.owner_id);
                                }
                                for entry in trailing_haptic_owners.drain(..) {
                                    haptics.stop_owner(entry.owner_id);
                                }
                            }
                            continue;
                        };
                        let sample = if follow.range_unit == 1 {
                            if travel > 0.0 { position / travel } else { 0.0 }
                        } else {
                            position
                        };
                        let range = follow.range_end - follow.range_start;
                        let progress = if range.abs() > 1e-6 {
                            ((sample - follow.range_start) / range).clamp(0.0, 1.0)
                        } else if sample >= follow.range_end {
                            1.0
                        } else {
                            0.0
                        };
                        (
                            anim.start_seconds() + progress * anim.duration_seconds(),
                            true,
                        )
                    } else if reset_now {
                        (anim.start_seconds(), false)
                    } else {
                        continue;
                    };
                    if from_live_source {
                        let PlayingMotion { targets, kind, .. } = &mut self.playing[mi];
                        if let PlayingKind::Follow {
                            last_time,
                            haptic_owners,
                            ..
                        } = kind
                        {
                            match *last_time {
                                None => {
                                    *last_time = Some(eval_time);
                                }
                                Some(prev_time) => {
                                    if anim.has_haptic_tracks
                                        && (eval_time - prev_time).abs() > 1e-7
                                    {
                                        let reverse = eval_time < prev_time;
                                        let scrub_speed = if dt > 1e-7 {
                                            (eval_time - prev_time).abs() / dt
                                        } else {
                                            0.0
                                        };
                                        collect_segment_haptics(
                                            anim,
                                            targets,
                                            tree,
                                            haptics,
                                            haptic_owners,
                                            prev_time,
                                            eval_time,
                                            reverse,
                                            false,
                                            true,
                                            scrub_speed,
                                            0.0,
                                            dt.max(0.0) * 1000.0,
                                        );
                                    }
                                    *last_time = Some(eval_time);
                                }
                            }
                        }
                    }
                    eval_animation_tracks(
                        anim,
                        &self.interpolators,
                        &self.playing[mi].targets,
                        eval_time,
                        out_writes,
                    );
                }
                _ => {
                    if self.advance_state_machine_slot(mi, dt, tree, haptics, out_writes) {
                        active_motions = active_motions.saturating_add(1);
                    }
                }
            }
        }

        // Advance standalone spring transitions (Magic Move flights).
        let mut ti = 0usize;
        while ti < self.transitions.len() {
            let tr = &mut self.transitions[ti];
            tr.elapsed += dt;
            let factor = if tr.duration > 0.0 {
                (tr.elapsed / tr.duration).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let eased = tr.spring.evaluate(factor, tr.duration);
            let value = tr.from + (tr.to - tr.from) * eased;
            out_writes.push(PropertyWrite {
                target: tr.target,
                property: tr.property,
                value: MotionValue::Number(value),
            });
            if tr.is_done() {
                self.transitions.swap_remove(ti);
            } else {
                ti += 1;
            }
        }

        MotionAdvanceStats {
            active_motions,
            writes_emitted: out_writes.len(),
            exits_completed: out_completed_exits.len(),
            owes_time: self.has_active_time_motions(),
        }
    }

    fn advance_state_machine_slot(
        &mut self,
        mi: usize,
        dt: f32,
        tree: &TreeTable,
        haptics: &mut HapticQueue,
        out_writes: &mut Vec<PropertyWrite>,
    ) -> bool {
        let PlayingMotion {
            motion_id,
            rng_state,
            targets,
            event_targets,
            trailing_haptic_owners,
            kind,
            ..
        } = &mut self.playing[mi];
        let motion_id = *motion_id;
        let PlayingKind::StateMachine {
            inputs,
            layers,
            started,
            ..
        } = kind
        else {
            return false;
        };
        let first_step = !*started;
        let step_dt = if *started { dt.max(0.0) } else { 0.0 };
        *started = true;
        let mut sm_owes_time = false;
        self.layer_accum.clear();

        let fire_list = |fire_ids: &[usize],
                         occurs_filter: Option<u8>,
                         sm_fire_events: &[SmFireEventDef],
                         events: &[MotionEventDef],
                         reported: &mut Vec<String>| {
            for &fe_idx in fire_ids {
                if let Some(fe) = sm_fire_events.get(fe_idx)
                    && occurs_filter.is_none_or(|f| fe.occurs == f)
                    && let Some(ev_idx) = fe.event_idx
                    && let Some(ev) = events.get(ev_idx)
                    && !ev.name.is_empty()
                {
                    reported.push(ev.name.clone());
                }
            }
        };

        for (layer_ord, layer) in layers.iter_mut().enumerate() {
            // 0. Check StateTransitionHold (`isHold`, 60023): fast 1-bool check when no holds exist.
            let layer_has_holds = self
                .sm_layers
                .get(layer.layer_idx)
                .is_some_and(|l| l.has_holds);
            let check_layer_held = |cur: Option<usize>, from: Option<(usize, f32)>| -> bool {
                if !layer_has_holds {
                    return false;
                }
                let check_state_held = |sid: usize| -> bool {
                    let Some(st) = self.sm_states.get(sid) else {
                        return false;
                    };
                    st.transitions.iter().any(|&tr_idx| {
                        self.sm_transitions.get(tr_idx).is_some_and(|tr| {
                            tr.is_hold
                                && (tr.flags & TRANSITION_FLAG_DISABLED) == 0
                                && tr.state_to_idx == Some(sid)
                                && !tr.conditions.is_empty()
                                && tr.conditions.iter().all(|&cidx| {
                                    self.sm_conditions
                                        .get(cidx)
                                        .is_some_and(|c| eval_condition(c, inputs))
                                })
                        })
                    })
                };
                cur.is_some_and(check_state_held)
                    || from.is_some_and(|(from_sid, _)| check_state_held(from_sid))
            };
            let mut is_held = check_layer_held(layer.current_state, layer.from_state);

            // 1. Evaluate transitions from Entry, AnyState, or current_state.
            let any_state = self.sm_layers.get(layer.layer_idx).and_then(|l| {
                l.states
                    .iter()
                    .copied()
                    .find(|&sid| self.sm_states.get(sid).is_some_and(|s| s.kind.is_any()))
            });

            let mut entered_fresh = first_step;
            if let Some(tr_idx) = pick_sm_transition(
                any_state,
                layer.current_state,
                layer.state_time,
                is_held,
                false,
                &self.sm_states,
                &self.sm_transitions,
                &self.sm_conditions,
                &self.animations,
                inputs,
                rng_state,
            ) && let Some(tr) = self.sm_transitions.get(tr_idx)
                && let Some(dest) = tr.state_to_idx
            {
                let prev = layer.current_state;
                transition_layer_haptic_owner(
                    layer,
                    trailing_haptic_owners,
                    prev,
                    tr,
                    layer.state_time,
                    &self.sm_states,
                    &self.animations,
                    haptics,
                );
                if let Some(p) = prev
                    && let Some(pst) = self.sm_states.get(p)
                {
                    fire_list(
                        &pst.fire_events,
                        Some(1),
                        &self.sm_fire_events,
                        &self.events,
                        &mut self.reported_events,
                    );
                }
                fire_list(
                    &tr.fire_events,
                    None,
                    &self.sm_fire_events,
                    &self.events,
                    &mut self.reported_events,
                );
                let mix_dur = if (tr.flags & TRANSITION_FLAG_DURATION_IS_PERCENTAGE) != 0 {
                    let from_dur = prev
                        .and_then(|p| self.sm_states.get(p))
                        .and_then(|s| state_duration_seconds(s, &self.animations))
                        .unwrap_or(0.0);
                    tr.duration_ms as f32 / 100.0 * from_dur
                } else {
                    tr.duration_ms as f32 / 1000.0
                };
                if mix_dur > 0.0
                    && let Some(p) = prev
                    && self
                        .sm_states
                        .get(p)
                        .is_some_and(|s| s.kind.is_pose_state())
                {
                    layer.from_state = Some((p, layer.state_time));
                    layer.from_blend_times = std::mem::take(&mut layer.blend_times);
                    layer.mix_elapsed = 0.0;
                    layer.mix_duration = mix_dur;
                    layer.mix_interp_type = tr.interp_type;
                    layer.mix_interp_id = tr.interp_id;
                } else {
                    layer.from_state = None;
                    layer.from_blend_times.clear();
                    layer.mix_duration = 0.0;
                }
                layer.current_state = Some(dest);
                init_layer_state_times(layer, dest, &self.sm_states, &self.animations);
                if let Some(dst) = self.sm_states.get(dest) {
                    fire_list(
                        &dst.fire_events,
                        Some(0),
                        &self.sm_fire_events,
                        &self.events,
                        &mut self.reported_events,
                    );
                }
                self.state_changes.push(StateChangeReport {
                    motion_id,
                    layer_index: layer_ord,
                    state_index: dest,
                });
                entered_fresh = true;
                sm_owes_time = true;
                is_held = check_layer_held(layer.current_state, layer.from_state);
            }

            // While held: freeze clocks and emit zero writes; layer owes its pose until release.
            if is_held {
                layer.owes_pose = true;
                continue;
            }
            layer.owes_pose = false;

            // 2. Advance active state time (and cross-fade mix if blending), firing callback cues.
            let mut raw_after_advance = layer.state_time;
            let mut prev_eff_speed = 1.0f32;
            if let Some(cur_sid) = layer.current_state
                && let Some(st) = self.sm_states.get(cur_sid)
            {
                match &st.kind {
                    SmStateKind::Animation(aidx) => {
                        if let Some(anim) = self.animations.get(*aidx as usize) {
                            let start = anim.start_seconds();
                            let end = anim.end_seconds();
                            let span = (end - start).max(0.0);
                            let prev_time = layer.state_time;
                            let eff_speed = anim.speed * st.speed;
                            prev_eff_speed = eff_speed;
                            raw_after_advance = prev_time + step_dt * eff_speed;
                            let exit_cap = if anim.has_haptic_tracks {
                                next_exit_time_dt(
                                    cur_sid,
                                    prev_time,
                                    eff_speed,
                                    step_dt,
                                    is_held,
                                    &self.sm_states,
                                    &self.sm_transitions,
                                    &self.sm_conditions,
                                    &self.animations,
                                    inputs,
                                )
                            } else {
                                None
                            };
                            let loop_next_time = if anim.loop_mode == LoopMode::Loop {
                                let sweep_dt = exit_cap.unwrap_or(step_dt);
                                Some(step_loop_cursor_and_haptics(
                                    anim,
                                    targets,
                                    tree,
                                    haptics,
                                    &mut layer.haptic_owners,
                                    prev_time,
                                    eff_speed < 0.0,
                                    eff_speed.abs(),
                                    anim.has_haptic_tracks,
                                    exit_cap.is_some(),
                                    sweep_dt,
                                    0.0,
                                    step_dt * 1000.0,
                                    entered_fresh,
                                ))
                            } else {
                                if anim.has_haptic_tracks {
                                    let sweep_dt = exit_cap.unwrap_or(step_dt);
                                    let dir = if eff_speed < 0.0 { -1.0 } else { 1.0 };
                                    sweep_animation_haptics(
                                        anim,
                                        targets,
                                        tree,
                                        haptics,
                                        &mut layer.haptic_owners,
                                        prev_time,
                                        dir,
                                        eff_speed.abs(),
                                        anim.loop_mode == LoopMode::PingPong,
                                        exit_cap.is_some(),
                                        sweep_dt,
                                        0.0,
                                        step_dt * 1000.0,
                                        entered_fresh,
                                    );
                                }
                                None
                            };
                            match anim.loop_mode {
                                LoopMode::OneShot => {
                                    layer.state_time = raw_after_advance.clamp(start, end);
                                    collect_animation_callbacks(
                                        anim,
                                        event_targets,
                                        &self.events,
                                        prev_time,
                                        layer.state_time,
                                        entered_fresh,
                                        &mut self.reported_events,
                                    );
                                    if (eff_speed > 0.0 && layer.state_time + 1e-5 < end)
                                        || (eff_speed < 0.0 && layer.state_time - 1e-5 > start)
                                    {
                                        sm_owes_time = true;
                                    }
                                }
                                LoopMode::Loop if span > 0.0 => {
                                    layer.state_time = loop_next_time.unwrap_or(start);
                                    if eff_speed >= 0.0 && raw_after_advance >= end - 1e-5 {
                                        collect_animation_callbacks(
                                            anim,
                                            event_targets,
                                            &self.events,
                                            prev_time,
                                            end,
                                            entered_fresh,
                                            &mut self.reported_events,
                                        );
                                        if raw_after_advance > end + 1e-5 {
                                            collect_animation_callbacks(
                                                anim,
                                                event_targets,
                                                &self.events,
                                                start,
                                                layer.state_time,
                                                true,
                                                &mut self.reported_events,
                                            );
                                        }
                                    } else if eff_speed < 0.0 && raw_after_advance <= start + 1e-5 {
                                        collect_animation_callbacks(
                                            anim,
                                            event_targets,
                                            &self.events,
                                            prev_time,
                                            start,
                                            entered_fresh,
                                            &mut self.reported_events,
                                        );
                                        if raw_after_advance < start - 1e-5 {
                                            collect_animation_callbacks(
                                                anim,
                                                event_targets,
                                                &self.events,
                                                end,
                                                layer.state_time,
                                                true,
                                                &mut self.reported_events,
                                            );
                                        }
                                    } else {
                                        collect_animation_callbacks(
                                            anim,
                                            event_targets,
                                            &self.events,
                                            prev_time,
                                            raw_after_advance,
                                            entered_fresh,
                                            &mut self.reported_events,
                                        );
                                    }
                                    if eff_speed != 0.0 {
                                        sm_owes_time = true;
                                    }
                                }
                                LoopMode::PingPong if span > 0.0 => {
                                    let cycle = 2.0 * span;
                                    layer.state_time =
                                        start + (raw_after_advance - start).rem_euclid(cycle);
                                    if eff_speed != 0.0 {
                                        sm_owes_time = true;
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    SmStateKind::Blend1D { anims, .. } => {
                        if layer.blend_times.len() != anims.len() {
                            layer.blend_times = anims
                                .iter()
                                .map(|ba| {
                                    self.animations
                                        .get(ba.anim_idx as usize)
                                        .map_or(0.0, |a| state_start_time(a, st.speed))
                                })
                                .collect();
                        }
                        for (i, ba) in anims.iter().enumerate() {
                            if let Some(anim) = self.animations.get(ba.anim_idx as usize) {
                                let eff_speed = anim.speed * st.speed;
                                let (next_t, owes) = advance_anim_time(
                                    anim,
                                    layer.blend_times[i],
                                    eff_speed,
                                    step_dt,
                                );
                                layer.blend_times[i] = next_t;
                                if owes {
                                    sm_owes_time = true;
                                }
                            }
                        }
                        layer.state_time += step_dt * st.speed;
                        raw_after_advance = layer.state_time;
                        prev_eff_speed = st.speed;
                    }
                    SmStateKind::BlendDirect { anims } => {
                        if layer.blend_times.len() != anims.len() {
                            layer.blend_times = anims
                                .iter()
                                .map(|ba| {
                                    self.animations
                                        .get(ba.anim_idx as usize)
                                        .map_or(0.0, |a| state_start_time(a, st.speed))
                                })
                                .collect();
                        }
                        for (i, ba) in anims.iter().enumerate() {
                            if let Some(anim) = self.animations.get(ba.anim_idx as usize) {
                                let eff_speed = anim.speed * st.speed;
                                let (next_t, owes) = advance_anim_time(
                                    anim,
                                    layer.blend_times[i],
                                    eff_speed,
                                    step_dt,
                                );
                                layer.blend_times[i] = next_t;
                                if owes {
                                    sm_owes_time = true;
                                }
                            }
                        }
                        layer.state_time += step_dt * st.speed;
                        raw_after_advance = layer.state_time;
                        prev_eff_speed = st.speed;
                    }
                    SmStateKind::Entry | SmStateKind::Any | SmStateKind::Exit => {}
                }
            }

            let mix = if layer.from_state.is_some() && layer.mix_duration > 0.0 {
                layer.mix_elapsed += step_dt;
                let raw = (layer.mix_elapsed / layer.mix_duration).clamp(0.0, 1.0);
                let eased = if layer.mix_interp_type == 2
                    && let Some(&interp) = self.interpolators.get(layer.mix_interp_id as usize)
                {
                    interp.evaluate(raw, layer.mix_duration)
                } else {
                    raw
                };
                if raw >= 1.0 {
                    layer.from_state = None;
                    layer.from_blend_times.clear();
                    1.0
                } else {
                    sm_owes_time = true;
                    eased
                }
            } else {
                1.0
            };

            // 3. Emit blended or unblended state writes into `self.layer_writes`.
            self.layer_writes.clear();
            if mix < 1.0
                && let Some((from_sid, from_time)) = layer.from_state
                && let Some(from_st) = self.sm_states.get(from_sid)
                && from_st.kind.is_pose_state()
                && let Some(cur_sid) = layer.current_state
                && let Some(cur_st) = self.sm_states.get(cur_sid)
                && cur_st.kind.is_pose_state()
            {
                self.blend_scratch.clear();
                self.blend_from_scratch.clear();
                self.blend_to_scratch.clear();
                eval_sm_state(
                    from_st,
                    from_time,
                    &layer.from_blend_times,
                    inputs,
                    &self.animations,
                    &self.interpolators,
                    targets,
                    &mut self.eval_scratch,
                    &mut self.blend_from_scratch,
                );
                eval_sm_state(
                    cur_st,
                    layer.state_time,
                    &layer.blend_times,
                    inputs,
                    &self.animations,
                    &self.interpolators,
                    targets,
                    &mut self.eval_scratch,
                    &mut self.blend_to_scratch,
                );
                for w in &self.blend_from_scratch {
                    self.blend_scratch.push((w.target, w.property, w.value));
                }
                for w in &self.blend_to_scratch {
                    if let Some((_, _, existing)) = self
                        .blend_scratch
                        .iter_mut()
                        .find(|(t, p, _)| *t == w.target && *p == w.property)
                    {
                        *existing = lerp_motion_value(*existing, w.value, mix);
                    } else {
                        self.blend_scratch.push((w.target, w.property, w.value));
                    }
                }
                for &(target, property, value) in &self.blend_scratch {
                    self.layer_writes.push(PropertyWrite {
                        target,
                        property,
                        value,
                    });
                }
            } else if let Some(cur_sid) = layer.current_state
                && let Some(cur_st) = self.sm_states.get(cur_sid)
                && cur_st.kind.is_pose_state()
            {
                eval_sm_state(
                    cur_st,
                    layer.state_time,
                    &layer.blend_times,
                    inputs,
                    &self.animations,
                    &self.interpolators,
                    targets,
                    &mut self.eval_scratch,
                    &mut self.layer_writes,
                );
            }

            // 4. Post-advance exit-time transition chain (carrying leftover dt across
            //    short/instant states like `playing -> restoring(1ms) -> done` so a coarse
            //    step crosses mid-animation cues AND fires `done`'s `animationend` in the
            //    same advance, matching upstream Rive).
            if step_dt > 0.0 {
                let mut cur_raw = raw_after_advance;
                let mut cur_eff_speed = prev_eff_speed;
                let mut remaining_dt = step_dt;
                for _ in 0..8 {
                    let Some(tr_idx) = pick_sm_transition(
                        None,
                        layer.current_state,
                        cur_raw,
                        is_held,
                        true,
                        &self.sm_states,
                        &self.sm_transitions,
                        &self.sm_conditions,
                        &self.animations,
                        inputs,
                        rng_state,
                    ) else {
                        break;
                    };
                    let Some(tr) = self.sm_transitions.get(tr_idx) else {
                        break;
                    };
                    let Some(dest) = tr.state_to_idx else {
                        break;
                    };
                    let prev = layer.current_state;
                    let exit_sec = prev
                        .and_then(|p| self.sm_states.get(p))
                        .and_then(|st| state_exit_target(st, tr, &self.animations))
                        .map(|(target, _)| target)
                        .unwrap_or(cur_raw);
                    let leftover_dt = if cur_eff_speed.abs() > 1e-6 {
                        ((cur_raw - exit_sec) / cur_eff_speed)
                            .max(0.0)
                            .min(remaining_dt)
                    } else {
                        0.0
                    };
                    let entered_at_step_ms = ((step_dt - leftover_dt).max(0.0)) * 1000.0;
                    remaining_dt = leftover_dt;

                    transition_layer_haptic_owner(
                        layer,
                        trailing_haptic_owners,
                        prev,
                        tr,
                        exit_sec,
                        &self.sm_states,
                        &self.animations,
                        haptics,
                    );

                    if let Some(p) = prev
                        && let Some(pst) = self.sm_states.get(p)
                    {
                        fire_list(
                            &pst.fire_events,
                            Some(1),
                            &self.sm_fire_events,
                            &self.events,
                            &mut self.reported_events,
                        );
                    }
                    fire_list(
                        &tr.fire_events,
                        None,
                        &self.sm_fire_events,
                        &self.events,
                        &mut self.reported_events,
                    );
                    layer.from_state = None;
                    layer.from_blend_times.clear();
                    layer.mix_duration = 0.0;
                    layer.current_state = Some(dest);
                    init_layer_state_times(layer, dest, &self.sm_states, &self.animations);
                    let dest_start = layer.state_time;
                    if let Some(dst) = self.sm_states.get(dest) {
                        fire_list(
                            &dst.fire_events,
                            Some(0),
                            &self.sm_fire_events,
                            &self.events,
                            &mut self.reported_events,
                        );
                    }
                    self.state_changes.push(StateChangeReport {
                        motion_id,
                        layer_index: layer_ord,
                        state_index: dest,
                    });
                    if let Some(dst) = self.sm_states.get(dest)
                        && let SmStateKind::Animation(aidx) = dst.kind
                        && let Some(anim) = self.animations.get(aidx as usize)
                    {
                        let start = anim.start_seconds();
                        let end = anim.end_seconds();
                        let span = (end - start).max(0.0);
                        let dest_eff_speed = anim.speed * dst.speed;
                        let next_raw = dest_start + leftover_dt * dest_eff_speed;
                        let exit_cap = if anim.has_haptic_tracks {
                            next_exit_time_dt(
                                dest,
                                dest_start,
                                dest_eff_speed,
                                leftover_dt,
                                false,
                                &self.sm_states,
                                &self.sm_transitions,
                                &self.sm_conditions,
                                &self.animations,
                                inputs,
                            )
                        } else {
                            None
                        };
                        let loop_next_time = if anim.loop_mode == LoopMode::Loop {
                            let sweep_dt = exit_cap.unwrap_or(leftover_dt);
                            Some(step_loop_cursor_and_haptics(
                                anim,
                                targets,
                                tree,
                                haptics,
                                &mut layer.haptic_owners,
                                dest_start,
                                dest_eff_speed < 0.0,
                                dest_eff_speed.abs(),
                                anim.has_haptic_tracks,
                                exit_cap.is_some(),
                                sweep_dt,
                                entered_at_step_ms,
                                step_dt * 1000.0,
                                true,
                            ))
                        } else {
                            if anim.has_haptic_tracks {
                                let sweep_dt = exit_cap.unwrap_or(leftover_dt);
                                let dir = if dest_eff_speed < 0.0 { -1.0 } else { 1.0 };
                                sweep_animation_haptics(
                                    anim,
                                    targets,
                                    tree,
                                    haptics,
                                    &mut layer.haptic_owners,
                                    dest_start,
                                    dir,
                                    dest_eff_speed.abs(),
                                    anim.loop_mode == LoopMode::PingPong,
                                    exit_cap.is_some(),
                                    sweep_dt,
                                    entered_at_step_ms,
                                    step_dt * 1000.0,
                                    true,
                                );
                            }
                            None
                        };
                        match anim.loop_mode {
                            LoopMode::OneShot => {
                                layer.state_time = next_raw.clamp(start, end);
                                collect_animation_callbacks(
                                    anim,
                                    event_targets,
                                    &self.events,
                                    dest_start,
                                    layer.state_time,
                                    true,
                                    &mut self.reported_events,
                                );
                            }
                            LoopMode::Loop if span > 0.0 => {
                                layer.state_time = loop_next_time.unwrap_or(start);
                            }
                            LoopMode::PingPong if span > 0.0 => {
                                layer.state_time =
                                    start + (next_raw - start).rem_euclid(2.0 * span);
                            }
                            _ => {
                                layer.state_time = next_raw;
                            }
                        }
                        let mut tmp_next = Vec::new();
                        eval_animation_tracks(
                            anim,
                            &self.interpolators,
                            targets,
                            eval_time_for(anim, layer.state_time),
                            &mut tmp_next,
                        );
                        for w in tmp_next {
                            if let Some(existing) = self
                                .layer_writes
                                .iter_mut()
                                .find(|e| e.target == w.target && e.property == w.property)
                            {
                                existing.value = w.value;
                            } else {
                                self.layer_writes.push(w);
                            }
                        }
                        cur_raw = next_raw;
                        cur_eff_speed = dest_eff_speed;
                        if (dest_eff_speed != 0.0 && anim.loop_mode != LoopMode::OneShot)
                            || (dest_eff_speed > 0.0 && layer.state_time + 1e-5 < end)
                            || (dest_eff_speed < 0.0 && layer.state_time - 1e-5 > start)
                        {
                            sm_owes_time = true;
                        }
                    } else if let Some(dst) = self.sm_states.get(dest)
                        && dst.kind.is_pose_state()
                    {
                        if leftover_dt > 0.0 {
                            match &dst.kind {
                                SmStateKind::Blend1D { anims, .. } => {
                                    for (i, ba) in anims.iter().enumerate() {
                                        if let Some(anim) =
                                            self.animations.get(ba.anim_idx as usize)
                                            && let Some(slot) = layer.blend_times.get_mut(i)
                                        {
                                            let (next_t, owes) = advance_anim_time(
                                                anim,
                                                *slot,
                                                anim.speed * dst.speed,
                                                leftover_dt,
                                            );
                                            *slot = next_t;
                                            if owes {
                                                sm_owes_time = true;
                                            }
                                        }
                                    }
                                    layer.state_time += leftover_dt * dst.speed;
                                }
                                SmStateKind::BlendDirect { anims } => {
                                    for (i, ba) in anims.iter().enumerate() {
                                        if let Some(anim) =
                                            self.animations.get(ba.anim_idx as usize)
                                            && let Some(slot) = layer.blend_times.get_mut(i)
                                        {
                                            let (next_t, owes) = advance_anim_time(
                                                anim,
                                                *slot,
                                                anim.speed * dst.speed,
                                                leftover_dt,
                                            );
                                            *slot = next_t;
                                            if owes {
                                                sm_owes_time = true;
                                            }
                                        }
                                    }
                                    layer.state_time += leftover_dt * dst.speed;
                                }
                                _ => {}
                            }
                        }
                        let mut tmp_next = Vec::new();
                        eval_sm_state(
                            dst,
                            layer.state_time,
                            &layer.blend_times,
                            inputs,
                            &self.animations,
                            &self.interpolators,
                            targets,
                            &mut self.eval_scratch,
                            &mut tmp_next,
                        );
                        for w in tmp_next {
                            if let Some(existing) = self
                                .layer_writes
                                .iter_mut()
                                .find(|e| e.target == w.target && e.property == w.property)
                            {
                                existing.value = w.value;
                            } else {
                                self.layer_writes.push(w);
                            }
                        }
                        break;
                    } else {
                        break;
                    }
                }
            }

            // 5. Merge this layer's writes into the StateMachine accumulator using layer mix.
            let (layer_blend_mode, layer_weight) =
                self.sm_layers
                    .get(layer.layer_idx)
                    .map_or((0u8, 1.0f32), |ld| {
                        let raw_w = ld.mix_input_idx.and_then(|idx| inputs.get(idx)).map_or(
                            ld.mix_value,
                            |val| match *val {
                                SmInputValue::Number(n) if n.is_finite() => n,
                                _ => ld.mix_value,
                            },
                        );
                        (ld.blend_mode, raw_w.clamp(0.0, 1.0))
                    });
            merge_layer_writes(
                &mut self.layer_accum,
                &self.layer_writes,
                layer_blend_mode,
                layer_weight,
            );
        }

        out_writes.extend_from_slice(&self.layer_accum);

        // Clear fired triggers after all layers have evaluated this frame.
        for inp in inputs.iter_mut() {
            if let SmInputValue::Trigger(fired) = inp {
                *fired = false;
            }
        }
        sm_owes_time
    }
}

impl Default for MotionTable {
    fn default() -> Self {
        Self::new()
    }
}

#[inline]
fn next_xorshift64(state: &mut u64) -> u64 {
    let mut x = *state;
    if x == 0 {
        x = 0x9E37_79B9_7F4A_7C15;
    }
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *state = x;
    x
}

#[inline]
fn state_start_time(anim: &AnimationDef, state_speed: f32) -> f32 {
    if anim.speed * state_speed >= 0.0 {
        anim.start_seconds()
    } else {
        anim.end_seconds()
    }
}

fn state_duration_seconds(state: &SmStateDef, animations: &[AnimationDef]) -> Option<f32> {
    match &state.kind {
        SmStateKind::Animation(aidx) => animations
            .get(*aidx as usize)
            .map(AnimationDef::duration_seconds),
        SmStateKind::Blend1D { anims, .. } => anims.iter().find_map(|ba| {
            animations
                .get(ba.anim_idx as usize)
                .map(AnimationDef::duration_seconds)
        }),
        SmStateKind::BlendDirect { anims } => anims.iter().find_map(|ba| {
            animations
                .get(ba.anim_idx as usize)
                .map(AnimationDef::duration_seconds)
        }),
        SmStateKind::Entry | SmStateKind::Any | SmStateKind::Exit => None,
    }
}

fn init_layer_state_times(
    layer: &mut SmLayerRuntime,
    dest: usize,
    sm_states: &[SmStateDef],
    animations: &[AnimationDef],
) {
    layer.blend_times.clear();
    let Some(st) = sm_states.get(dest) else {
        layer.state_time = 0.0;
        return;
    };
    match &st.kind {
        SmStateKind::Animation(aidx) => {
            layer.state_time = animations
                .get(*aidx as usize)
                .map_or(0.0, |a| state_start_time(a, st.speed));
        }
        SmStateKind::Blend1D { anims, .. } => {
            layer.state_time = 0.0;
            layer.blend_times = anims
                .iter()
                .map(|ba| {
                    animations
                        .get(ba.anim_idx as usize)
                        .map_or(0.0, |a| state_start_time(a, st.speed))
                })
                .collect();
        }
        SmStateKind::BlendDirect { anims } => {
            layer.state_time = 0.0;
            layer.blend_times = anims
                .iter()
                .map(|ba| {
                    animations
                        .get(ba.anim_idx as usize)
                        .map_or(0.0, |a| state_start_time(a, st.speed))
                })
                .collect();
        }
        SmStateKind::Entry | SmStateKind::Any | SmStateKind::Exit => {
            layer.state_time = 0.0;
        }
    }
}

fn advance_anim_time(anim: &AnimationDef, time: f32, eff_speed: f32, dt: f32) -> (f32, bool) {
    let start = anim.start_seconds();
    let end = anim.end_seconds();
    let span = (end - start).max(0.0);
    let raw = time + dt * eff_speed;
    match anim.loop_mode {
        LoopMode::OneShot => {
            let clamped = raw.clamp(start, end);
            let owes = (eff_speed > 0.0 && clamped + 1e-5 < end)
                || (eff_speed < 0.0 && clamped - 1e-5 > start);
            (clamped, owes)
        }
        LoopMode::Loop if span > 0.0 => (start + (raw - start).rem_euclid(span), eff_speed != 0.0),
        LoopMode::PingPong if span > 0.0 => (
            start + (raw - start).rem_euclid(2.0 * span),
            eff_speed != 0.0,
        ),
        _ => (time, false),
    }
}

fn eval_time_for(anim: &AnimationDef, t: f32) -> f32 {
    if anim.loop_mode == LoopMode::PingPong {
        let start = anim.start_seconds();
        let end = anim.end_seconds();
        let span = (end - start).max(0.0);
        if span > 0.0 {
            let elapsed = (t - start).rem_euclid(2.0 * span);
            if elapsed <= span {
                start + elapsed
            } else {
                end - (elapsed - span)
            }
        } else {
            start
        }
    } else {
        t
    }
}

/// Compute `(exit_target_sec, eff_speed)` for an exit-time transition leaving `st`.
fn state_exit_target(
    st: &SmStateDef,
    tr: &SmTransitionDef,
    animations: &[AnimationDef],
) -> Option<(f32, f32)> {
    match &st.kind {
        SmStateKind::Animation(aidx) => {
            let anim = animations.get(*aidx as usize)?;
            let dur = anim.duration_seconds();
            let eff_speed = anim.speed * st.speed;
            let exit_offset = if (tr.flags & TRANSITION_FLAG_EXIT_TIME_IS_PERCENTAGE) != 0 {
                dur * (tr.exit_time as f32 / 100.0)
            } else {
                tr.exit_time as f32 / 1000.0
            };
            let target = if eff_speed >= 0.0 {
                anim.start_seconds() + exit_offset
            } else {
                anim.end_seconds() - exit_offset
            };
            Some((target, eff_speed))
        }
        SmStateKind::Blend1D { .. } | SmStateKind::BlendDirect { .. } => {
            let dur = state_duration_seconds(st, animations).unwrap_or(0.0);
            let eff_speed = st.speed;
            let exit_offset = if (tr.flags & TRANSITION_FLAG_EXIT_TIME_IS_PERCENTAGE) != 0 {
                dur * (tr.exit_time as f32 / 100.0)
            } else {
                tr.exit_time as f32 / 1000.0
            };
            let target = if eff_speed >= 0.0 {
                exit_offset
            } else {
                -exit_offset
            };
            Some((target, eff_speed))
        }
        SmStateKind::Entry | SmStateKind::Any | SmStateKind::Exit => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn pick_sm_transition(
    any_state: Option<usize>,
    cur_state: Option<usize>,
    state_time: f32,
    held: bool,
    exit_time_only: bool,
    sm_states: &[SmStateDef],
    sm_transitions: &[SmTransitionDef],
    sm_conditions: &[SmConditionDef],
    animations: &[AnimationDef],
    inputs: &[SmInputValue],
    rng_state: &mut u64,
) -> Option<usize> {
    for candidate_state in [any_state, cur_state].into_iter().flatten() {
        let Some(st) = sm_states.get(candidate_state) else {
            continue;
        };
        let is_random = (st.flags & STATE_FLAG_RANDOM) != 0;
        let mut random_candidates: Vec<(usize, u64)> = Vec::new();
        let mut total_weight: u64 = 0;

        for &tr_idx in &st.transitions {
            let Some(tr) = sm_transitions.get(tr_idx) else {
                continue;
            };
            if tr.is_hold || (tr.flags & TRANSITION_FLAG_DISABLED) != 0 {
                continue;
            }
            if exit_time_only && (tr.flags & TRANSITION_FLAG_ENABLE_EXIT_TIME) == 0 {
                continue;
            }
            let Some(dest) = tr.state_to_idx else {
                continue;
            };
            if Some(dest) == cur_state && st.kind.is_any() {
                let dst_reset = sm_states
                    .get(dest)
                    .is_some_and(|d| (d.flags & STATE_FLAG_RESET) != 0);
                // Only trigger-gated AnyState transitions may self-reset; unconditional
                // or persistent conditions would otherwise re-enter on every step.
                let has_trigger = tr.conditions.iter().any(|&cidx| {
                    sm_conditions
                        .get(cidx)
                        .and_then(|c| c.input_idx)
                        .and_then(|idx| inputs.get(idx))
                        .is_some_and(|v| matches!(v, SmInputValue::Trigger(_)))
                });
                if ((st.flags & STATE_FLAG_RESET) == 0 && !dst_reset) || !has_trigger {
                    continue;
                }
            }
            if (tr.flags & TRANSITION_FLAG_ENABLE_EXIT_TIME) != 0 {
                if held {
                    continue;
                }
                if let Some((exit_target, eff_speed)) = state_exit_target(st, tr, animations) {
                    if eff_speed >= 0.0 {
                        if state_time + 1e-5 < exit_target {
                            continue;
                        }
                    } else if state_time - 1e-5 > exit_target {
                        continue;
                    }
                }
            }
            let all_met = tr.conditions.iter().all(|&cidx| {
                sm_conditions
                    .get(cidx)
                    .is_some_and(|c| eval_condition(c, inputs))
            });
            if all_met {
                if is_random {
                    let w = u64::from(tr.random_weight);
                    total_weight = total_weight.saturating_add(w);
                    if w > 0 {
                        random_candidates.push((tr_idx, w));
                    }
                } else {
                    return Some(tr_idx);
                }
            }
        }

        if is_random && total_weight > 0 {
            let mut roll = next_xorshift64(rng_state) % total_weight;
            for (tr_idx, w) in random_candidates {
                if roll < w {
                    return Some(tr_idx);
                }
                roll -= w;
            }
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn eval_sm_state(
    state: &SmStateDef,
    state_time: f32,
    blend_times: &[f32],
    inputs: &[SmInputValue],
    animations: &[AnimationDef],
    interpolators: &[InterpolatorDef],
    targets: &[Option<NodeIdx>],
    scratch: &mut Vec<PropertyWrite>,
    out: &mut Vec<PropertyWrite>,
) {
    match &state.kind {
        SmStateKind::Animation(aidx) => {
            if let Some(anim) = animations.get(*aidx as usize) {
                eval_animation_tracks(
                    anim,
                    interpolators,
                    targets,
                    eval_time_for(anim, state_time),
                    out,
                );
            }
        }
        SmStateKind::Blend1D {
            input_idx, anims, ..
        } => {
            if anims.is_empty() {
                return;
            }
            let input_val = input_idx
                .and_then(|idx| inputs.get(idx))
                .map_or(0.0, |v| match *v {
                    SmInputValue::Number(n) if n.is_finite() => n,
                    _ => 0.0,
                });
            if anims.len() == 1 || input_val <= anims[0].value {
                if let Some(anim) = animations.get(anims[0].anim_idx as usize) {
                    let t = blend_times
                        .first()
                        .copied()
                        .unwrap_or_else(|| state_start_time(anim, state.speed));
                    eval_animation_tracks(
                        anim,
                        interpolators,
                        targets,
                        eval_time_for(anim, t),
                        out,
                    );
                }
                return;
            }
            let last = anims.len() - 1;
            if input_val >= anims[last].value {
                if let Some(anim) = animations.get(anims[last].anim_idx as usize) {
                    let t = blend_times
                        .get(last)
                        .copied()
                        .unwrap_or_else(|| state_start_time(anim, state.speed));
                    eval_animation_tracks(
                        anim,
                        interpolators,
                        targets,
                        eval_time_for(anim, t),
                        out,
                    );
                }
                return;
            }
            let hi = anims.partition_point(|a| a.value < input_val);
            let lo = hi.saturating_sub(1);
            let denom = anims[hi].value - anims[lo].value;
            if denom.abs() <= 1e-6 || (input_val - anims[hi].value).abs() <= 1e-6 {
                if let Some(anim) = animations.get(anims[hi].anim_idx as usize) {
                    let t = blend_times
                        .get(hi)
                        .copied()
                        .unwrap_or_else(|| state_start_time(anim, state.speed));
                    eval_animation_tracks(
                        anim,
                        interpolators,
                        targets,
                        eval_time_for(anim, t),
                        out,
                    );
                }
                return;
            }
            let mix = ((input_val - anims[lo].value) / denom).clamp(0.0, 1.0);
            let base = out.len();
            if let Some(lo_anim) = animations.get(anims[lo].anim_idx as usize) {
                let t = blend_times
                    .get(lo)
                    .copied()
                    .unwrap_or_else(|| state_start_time(lo_anim, state.speed));
                eval_animation_tracks(
                    lo_anim,
                    interpolators,
                    targets,
                    eval_time_for(lo_anim, t),
                    out,
                );
            }
            if let Some(hi_anim) = animations.get(anims[hi].anim_idx as usize) {
                let t = blend_times
                    .get(hi)
                    .copied()
                    .unwrap_or_else(|| state_start_time(hi_anim, state.speed));
                scratch.clear();
                eval_animation_tracks(
                    hi_anim,
                    interpolators,
                    targets,
                    eval_time_for(hi_anim, t),
                    scratch,
                );
                for &w in scratch.iter() {
                    if let Some(existing) = out[base..]
                        .iter_mut()
                        .find(|e| e.target == w.target && e.property == w.property)
                    {
                        existing.value = lerp_motion_value(existing.value, w.value, mix);
                    } else {
                        out.push(w);
                    }
                }
            }
        }
        SmStateKind::BlendDirect { anims } => {
            if anims.is_empty() {
                return;
            }
            // The first active child (weight > 0) touching `(target, property)` seeds the
            // state buffer directly because `MotionTable` emits writes without reading
            // resting scene property values; subsequent active children lerp over it by weight.
            let base = out.len();
            for (i, ba) in anims.iter().enumerate() {
                let raw_weight = if ba.source == 1 {
                    ba.mix_value / 100.0
                } else {
                    ba.input_idx
                        .and_then(|idx| inputs.get(idx))
                        .map_or(0.0, |v| match *v {
                            SmInputValue::Number(n) if n.is_finite() => n / 100.0,
                            _ => 0.0,
                        })
                };
                let weight = raw_weight.clamp(0.0, 1.0);
                if weight <= 0.0 {
                    continue;
                }
                let Some(anim) = animations.get(ba.anim_idx as usize) else {
                    continue;
                };
                let t = blend_times
                    .get(i)
                    .copied()
                    .unwrap_or_else(|| state_start_time(anim, state.speed));
                scratch.clear();
                eval_animation_tracks(
                    anim,
                    interpolators,
                    targets,
                    eval_time_for(anim, t),
                    scratch,
                );
                for &w in scratch.iter() {
                    if let Some(existing) = out[base..]
                        .iter_mut()
                        .find(|e| e.target == w.target && e.property == w.property)
                    {
                        existing.value = lerp_motion_value(existing.value, w.value, weight);
                    } else {
                        out.push(w);
                    }
                }
            }
        }
        SmStateKind::Entry | SmStateKind::Any | SmStateKind::Exit => {}
    }
}

/// Combine one layer's evaluated writes into the state machine accumulator.
///
/// For the first layer touching `(target, property)`:
/// - `Override` (`blend_mode == 0`) seeds the accumulator directly (matching
///   `BlendDirect`'s first-active-child behavior) because `MotionTable` emits
///   writes without reading resting scene property values.
/// - `Additive` (`blend_mode == 1`) scales numeric values by `weight` (from an
///   implicit `0.0` baseline) and gates non-numeric values on `weight >= 0.5`,
///   matching layered `Additive` semantics.
fn merge_layer_writes(
    accum: &mut Vec<PropertyWrite>,
    layer_writes: &[PropertyWrite],
    blend_mode: u8,
    weight: f32,
) {
    if weight <= 0.0 || layer_writes.is_empty() {
        return;
    }
    for &w in layer_writes {
        if let Some(existing) = accum
            .iter_mut()
            .find(|e| e.target == w.target && e.property == w.property)
        {
            if blend_mode == 1 {
                match (existing.value, w.value) {
                    (MotionValue::Number(prev), MotionValue::Number(next)) => {
                        existing.value = MotionValue::Number(prev + next * weight);
                    }
                    _ => {
                        if weight >= 0.5 {
                            existing.value = w.value;
                        }
                    }
                }
            } else if weight >= 1.0 {
                existing.value = w.value;
            } else {
                existing.value = lerp_motion_value(existing.value, w.value, weight);
            }
        } else if blend_mode == 1 {
            match w.value {
                MotionValue::Number(next) => {
                    accum.push(PropertyWrite {
                        target: w.target,
                        property: w.property,
                        value: MotionValue::Number(next * weight),
                    });
                }
                other => {
                    if weight >= 0.5 {
                        accum.push(PropertyWrite {
                            target: w.target,
                            property: w.property,
                            value: other,
                        });
                    }
                }
            }
        } else {
            accum.push(w);
        }
    }
}

fn eval_condition(cond: &SmConditionDef, inputs: &[SmInputValue]) -> bool {
    let Some(idx) = cond.input_idx else {
        return false;
    };
    let Some(&val) = inputs.get(idx) else {
        return false;
    };
    match val {
        SmInputValue::Trigger(fired) => fired,
        SmInputValue::Bool(b) => match cond.op {
            0 => b,  // Equal (true)
            1 => !b, // NotEqual (false)
            _ => b,
        },
        SmInputValue::Number(lhs) => match cond.op {
            0 => (lhs - cond.rhs).abs() < 1e-6,
            1 => (lhs - cond.rhs).abs() >= 1e-6,
            2 => lhs <= cond.rhs,
            3 => lhs >= cond.rhs,
            4 => lhs < cond.rhs,
            5 => lhs > cond.rhs,
            _ => false,
        },
    }
}

fn collect_animation_callbacks(
    anim: &AnimationDef,
    event_targets: &[Option<usize>],
    events: &[MotionEventDef],
    prev_time: f32,
    curr_time: f32,
    include_start: bool,
    out_reported: &mut Vec<String>,
) {
    if event_targets.is_empty() {
        return;
    }
    let fps = anim.fps.max(1) as f32;
    let reverse = curr_time < prev_time;
    if !include_start && (curr_time - prev_time).abs() <= 1e-7 {
        return;
    }
    for track in &anim.tracks {
        if track.kind != TrackKind::Callback {
            continue;
        }
        let Some(Some(ev_idx)) = event_targets.get(track.slot as usize).copied() else {
            continue;
        };
        let Some(ev) = events.get(ev_idx) else {
            continue;
        };
        if ev.name.is_empty() {
            continue;
        }
        let start = track.range.start as usize;
        let end = track.range.end as usize;
        const EPS: f32 = 1e-5;
        for &frame in &anim.kf_frames[start..end] {
            let kf_sec = frame as f32 / fps;
            let hit = if include_start && (kf_sec - prev_time).abs() <= EPS {
                true
            } else if reverse {
                kf_sec >= curr_time - EPS && kf_sec < prev_time - EPS
            } else {
                kf_sec > prev_time + EPS && kf_sec <= curr_time + EPS
            };
            if hit {
                out_reported.push(ev.name.clone());
            }
        }
    }
}

fn eval_track_value(
    anim: &AnimationDef,
    interpolators: &[InterpolatorDef],
    track: &TrackDef,
    frame_f: f32,
    fps: f32,
) -> MotionValue {
    let start = track.range.start as usize;
    let end = track.range.end as usize;
    let frames = &anim.kf_frames[start..end];
    if frames.len() == 1 || frame_f <= frames[0] as f32 {
        read_kf_value(anim, track.kind, start)
    } else if frame_f >= frames[frames.len() - 1] as f32 {
        read_kf_value(anim, track.kind, end - 1)
    } else {
        // Binary search for the segment `[lo, lo + 1]` bracketing `frame_f`.
        let pos = frames.partition_point(|&f| (f as f32) <= frame_f);
        let lo = pos.saturating_sub(1);
        let hi = (lo + 1).min(frames.len() - 1);
        let idx_lo = start + lo;
        let idx_hi = start + hi;
        let interp_type = anim.kf_interp_type[idx_lo];
        if interp_type == 0 || matches!(track.kind, TrackKind::Bool | TrackKind::Unsigned) {
            read_kf_value(anim, track.kind, idx_lo)
        } else {
            let f0 = frames[lo] as f32;
            let f1 = frames[hi] as f32;
            let span = (f1 - f0).max(1e-6);
            let raw = ((frame_f - f0) / span).clamp(0.0, 1.0);
            let from_val = read_kf_value(anim, track.kind, idx_lo);
            let to_val = read_kf_value(anim, track.kind, idx_hi);
            if interp_type == 2
                && let Some(&interp) = interpolators.get(anim.kf_interp_id[idx_lo] as usize)
            {
                if let (
                    InterpolatorDef::CubicValue { x1, y1, x2, y2 },
                    MotionValue::Number(from),
                    MotionValue::Number(to),
                ) = (interp, from_val, to_val)
                {
                    MotionValue::Number(cubic_bezier_value(x1, y1, x2, y2, from, to, raw))
                } else {
                    let factor = interp.evaluate(raw, span / fps);
                    lerp_motion_value(from_val, to_val, factor)
                }
            } else {
                lerp_motion_value(from_val, to_val, raw)
            }
        }
    }
}

fn eval_animation_tracks(
    anim: &AnimationDef,
    interpolators: &[InterpolatorDef],
    targets: &[Option<NodeIdx>],
    time_sec: f32,
    out: &mut Vec<PropertyWrite>,
) {
    let fps = anim.fps.max(1) as f32;
    let frame_f = if anim.quantize {
        (time_sec * fps + 1e-5).floor()
    } else {
        time_sec * fps
    };

    for track in &anim.tracks {
        if matches!(track.kind, TrackKind::Callback | TrackKind::Haptic) {
            continue;
        }
        let Some(Some(target)) = targets.get(track.slot as usize).copied() else {
            continue;
        };
        if track.range.start >= track.range.end {
            continue;
        }
        let value = eval_track_value(anim, interpolators, track, frame_f, fps);
        out.push(PropertyWrite {
            target,
            property: track.property_key,
            value,
        });
    }
}

#[inline]
fn read_kf_value(anim: &AnimationDef, kind: TrackKind, idx: usize) -> MotionValue {
    match kind {
        TrackKind::Number => MotionValue::Number(anim.kf_f32[idx]),
        TrackKind::Color => MotionValue::Color(anim.kf_u32[idx]),
        TrackKind::Bool => MotionValue::Bool(anim.kf_bool[idx]),
        TrackKind::Unsigned => MotionValue::Unsigned(anim.kf_u32[idx]),
        TrackKind::Callback | TrackKind::Haptic => MotionValue::Unsigned(0),
    }
}

/// Evaluate a single discrete/linear track at an exact integer `frame` (used to
/// evaluate keyed `css_keys::DISPLAY`, `css_keys::VISIBILITY`, and
/// `PROP_DRAWABLE_FLAGS` at a haptic crossing frame without `f32` `frame / fps * fps`
/// round-trip drift).
fn eval_discrete_or_linear_track_at_frame(
    anim: &AnimationDef,
    track: &TrackDef,
    frame: u32,
) -> Option<MotionValue> {
    let start = track.range.start as usize;
    let end = track.range.end as usize;
    if start >= end {
        return None;
    }
    let frames = &anim.kf_frames[start..end];
    if frames.len() == 1 || frame <= frames[0] {
        return Some(read_kf_value(anim, track.kind, start));
    }
    if frame >= frames[frames.len() - 1] {
        return Some(read_kf_value(anim, track.kind, end - 1));
    }
    let pos = frames.partition_point(|&f| f <= frame);
    let lo = pos.saturating_sub(1);
    let hi = (lo + 1).min(frames.len() - 1);
    let idx_lo = start + lo;
    let idx_hi = start + hi;
    let interp_type = anim.kf_interp_type[idx_lo];
    if interp_type == 0 || matches!(track.kind, TrackKind::Bool | TrackKind::Unsigned) {
        Some(read_kf_value(anim, track.kind, idx_lo))
    } else {
        let f0 = f64::from(frames[lo]);
        let f1 = f64::from(frames[hi]);
        let span = (f1 - f0).max(1e-6);
        let raw = ((f64::from(frame) - f0) / span).clamp(0.0, 1.0) as f32;
        Some(lerp_motion_value(
            read_kf_value(anim, track.kind, idx_lo),
            read_kf_value(anim, track.kind, idx_hi),
            raw,
        ))
    }
}

/// Evaluate whether `host_node` is visible at exact integer `frame`, overlaying
/// any keyed `DISPLAY`, `VISIBILITY`, or `PROP_DRAWABLE_FLAGS` tracks in `anim`
/// onto the current tree flags so multi-percent jumps suppress hidden pulses
/// identically to finely-sampled scrubbing without `f32` round-trip drift.
fn is_haptic_owner_visible_at_frame(
    anim: &AnimationDef,
    targets: &[Option<NodeIdx>],
    tree: &TreeTable,
    host_node: NodeIdx,
    frame: u32,
) -> bool {
    if !anim.has_visibility_tracks {
        return is_haptic_owner_visible(tree, host_node);
    }

    let mut cursor = host_node;
    let mut resolved_css_vis: Option<bool> = None;
    while cursor.is_some() {
        if !tree.is_idx_alive(cursor) {
            return false;
        }
        let flags = tree.flags(cursor);
        if flags.contains(NodeFlags::ASLEEP) {
            return false;
        }

        // Check keyed CSS `display: none` (`COLLAPSED`) on `cursor`'s `CssStyle` child.
        let mut keyed_display: Option<bool> = None;
        let mut keyed_visibility: Option<bool> = None;
        let mut keyed_drawable_hidden: Option<bool> = None;
        for track in &anim.tracks {
            if !matches!(
                track.property_key,
                css_keys::DISPLAY | css_keys::VISIBILITY | PROP_DRAWABLE_FLAGS
            ) {
                continue;
            }
            let Some(Some(target)) = targets.get(track.slot as usize).copied() else {
                continue;
            };
            if !tree.is_idx_alive(target) {
                continue;
            }
            match track.property_key {
                css_keys::DISPLAY
                    if tree.kind(target) == NodeKind::CssStyle && tree.parent(target) == cursor =>
                {
                    if let Some(val) = eval_discrete_or_linear_track_at_frame(anim, track, frame) {
                        let is_none = match val {
                            MotionValue::Unsigned(v) => v == 3,
                            MotionValue::Number(v) => (v as u32) == 3,
                            _ => false,
                        };
                        keyed_display = Some(is_none);
                    }
                }
                css_keys::VISIBILITY
                    if resolved_css_vis.is_none()
                        && tree.kind(target) == NodeKind::CssStyle
                        && tree.parent(target) == cursor =>
                {
                    if let Some(val) = eval_discrete_or_linear_track_at_frame(anim, track, frame) {
                        let is_hidden = match val {
                            MotionValue::Unsigned(v) => v != 0,
                            MotionValue::Number(v) => v > 0.5,
                            MotionValue::Bool(b) => b,
                            _ => false,
                        };
                        keyed_visibility = Some(is_hidden);
                    }
                }
                PROP_DRAWABLE_FLAGS if resolved_css_vis.is_none() && target == cursor => {
                    if let Some(val) = eval_discrete_or_linear_track_at_frame(anim, track, frame) {
                        let hidden = match val {
                            MotionValue::Unsigned(bits) => (bits & 1) != 0,
                            _ => false,
                        };
                        keyed_drawable_hidden = Some(hidden);
                    }
                }
                _ => {}
            }
        }

        let is_collapsed = keyed_display.unwrap_or_else(|| flags.contains(NodeFlags::COLLAPSED));
        if is_collapsed {
            return false;
        }
        if resolved_css_vis.is_none() {
            if let Some(is_hidden) = keyed_visibility {
                resolved_css_vis = Some(!is_hidden);
            } else if let Some(hidden) = keyed_drawable_hidden {
                if hidden {
                    resolved_css_vis = Some(false);
                } else if flags.contains(NodeFlags::VISIBILITY_EXPLICIT_VISIBLE) {
                    resolved_css_vis = Some(true);
                }
            } else if flags.contains(NodeFlags::HIDDEN_IN_PLACE) {
                resolved_css_vis = Some(false);
            } else if flags.contains(NodeFlags::VISIBILITY_EXPLICIT_VISIBLE) {
                resolved_css_vis = Some(true);
            }
        }

        cursor = tree.parent(cursor);
    }
    resolved_css_vis.unwrap_or(true)
}

fn stop_motion_haptics(m: &mut PlayingMotion, haptics: &mut HapticQueue) {
    for entry in m.trailing_haptic_owners.drain(..) {
        haptics.stop_owner(entry.owner_id);
    }
    match &mut m.kind {
        PlayingKind::Animation { haptic_owners, .. } => {
            for entry in haptic_owners.drain(..) {
                haptics.stop_owner(entry.owner_id);
            }
        }
        PlayingKind::StateMachine { layers, .. } => {
            for layer in layers {
                for entry in layer.haptic_owners.drain(..) {
                    haptics.stop_owner(entry.owner_id);
                }
            }
        }
        PlayingKind::Follow {
            last_time,
            haptic_owners,
            ..
        } => {
            for entry in haptic_owners.drain(..) {
                haptics.stop_owner(entry.owner_id);
            }
            *last_time = None;
        }
    }
}

/// Direction-aware natural completion check for a state machine transition.
///
/// Only unconditional exit-time transitions leaving an animation state at its
/// directional playback boundary (`end` when playing forward, `start` when
/// playing in reverse) count as natural completion. Conditional/triggered
/// transitions and mid-play exit transitions (e.g. `exit-time = 50%`) are
/// treated as interruptions so departed haptics stop immediately.
fn is_natural_completion(
    prev: Option<usize>,
    tr: &SmTransitionDef,
    at_time: f32,
    sm_states: &[SmStateDef],
    animations: &[AnimationDef],
) -> bool {
    if !tr.conditions.is_empty() || (tr.flags & TRANSITION_FLAG_ENABLE_EXIT_TIME) == 0 {
        return false;
    }
    let Some(prev_sid) = prev else {
        return false;
    };
    let Some(pst) = sm_states.get(prev_sid) else {
        return false;
    };
    let SmStateKind::Animation(aidx) = pst.kind else {
        return false;
    };
    let Some(anim) = animations.get(aidx as usize) else {
        return false;
    };
    let Some((exit_target, eff_speed)) = state_exit_target(pst, tr, animations) else {
        return false;
    };
    let start = anim.start_seconds();
    let end = anim.end_seconds();
    let span = (end - start).max(0.0);
    const EPS: f32 = 1e-5;
    match anim.loop_mode {
        LoopMode::OneShot => {
            if eff_speed >= 0.0 {
                exit_target >= end - EPS && at_time >= end - EPS
            } else {
                exit_target <= start + EPS && at_time <= start + EPS
            }
        }
        LoopMode::Loop | LoopMode::PingPong => {
            if span <= 1e-6 {
                return true;
            }
            let origin = if eff_speed >= 0.0 { start } else { end };
            let travel = if eff_speed >= 0.0 {
                exit_target - origin
            } else {
                origin - exit_target
            };
            if travel < span - 1e-4 {
                return false;
            }
            let cycles = travel / span;
            (cycles - cycles.round()).abs() <= 1e-3 && (at_time - exit_target).abs() <= EPS
        }
    }
}

/// Single-source-of-truth `f64` loop stepper advancing both the stored playback
/// cursor and optional `TrackKind::Haptic` segments with identical wrap counts
/// and boundary semantics (eliminating any f32 `rem_euclid` vs. iterative-sweep
/// divergence across forward/reverse loops, multi-wraps, and exit-time caps).
#[allow(clippy::too_many_arguments)]
fn step_loop_cursor_and_haptics(
    anim: &AnimationDef,
    targets: &[Option<NodeIdx>],
    tree: &TreeTable,
    haptics: &mut HapticQueue,
    haptic_owners: &mut Vec<ActiveHapticOwner>,
    prev_time: f32,
    reverse: bool,
    abs_speed: f32,
    emit_haptics: bool,
    suppress_boundary_wrap: bool,
    seg_dt: f32,
    step_elapsed_ms: f32,
    max_step_ms: f32,
    entered_fresh: bool,
) -> f32 {
    let start = anim.start_seconds();
    let end = anim.end_seconds();
    let start_f = f64::from(start);
    let end_f = f64::from(end);
    let span_f = (end_f - start_f).max(0.0);

    if span_f <= 1e-9 {
        if emit_haptics && entered_fresh {
            collect_segment_haptics(
                anim,
                targets,
                tree,
                haptics,
                haptic_owners,
                start,
                start,
                reverse,
                true,
                false,
                abs_speed,
                step_elapsed_ms,
                max_step_ms,
            );
        }
        return start;
    }

    let speed_f = f64::from(abs_speed);
    let dt_f = f64::from(seg_dt.max(0.0));
    if dt_f <= 1e-9 || speed_f <= 1e-9 {
        if emit_haptics && entered_fresh {
            collect_segment_haptics(
                anim,
                targets,
                tree,
                haptics,
                haptic_owners,
                prev_time,
                prev_time,
                reverse,
                true,
                false,
                abs_speed,
                step_elapsed_ms,
                max_step_ms,
            );
        }
        return prev_time;
    }

    let mut cur = f64::from(prev_time).clamp(start_f, end_f);
    let mut rem_dist = dt_f * speed_f;
    let mut elapsed_ms = f64::from(step_elapsed_ms);
    let mut inc_start = entered_fresh;

    for _ in 0..64 {
        if !reverse {
            let dist_to_end = (end_f - cur).max(0.0);
            if rem_dist < dist_to_end {
                let next = cur + rem_dist;
                if emit_haptics {
                    collect_segment_haptics(
                        anim,
                        targets,
                        tree,
                        haptics,
                        haptic_owners,
                        cur as f32,
                        next as f32,
                        false,
                        inc_start,
                        true,
                        abs_speed,
                        elapsed_ms as f32,
                        max_step_ms,
                    );
                }
                return next as f32;
            }
            let consumed_dt = dist_to_end / speed_f;
            if emit_haptics {
                collect_segment_haptics(
                    anim,
                    targets,
                    tree,
                    haptics,
                    haptic_owners,
                    cur as f32,
                    end,
                    false,
                    inc_start,
                    true,
                    abs_speed,
                    elapsed_ms as f32,
                    max_step_ms,
                );
            }
            elapsed_ms += consumed_dt * 1000.0;
            rem_dist = (rem_dist - dist_to_end).max(0.0);
            cur = start_f;
            inc_start = true;
            if suppress_boundary_wrap && rem_dist <= 1e-5 {
                return start;
            }
            if rem_dist <= 1e-9 {
                if emit_haptics && !suppress_boundary_wrap {
                    collect_segment_haptics(
                        anim,
                        targets,
                        tree,
                        haptics,
                        haptic_owners,
                        start,
                        start,
                        false,
                        true,
                        false,
                        abs_speed,
                        elapsed_ms as f32,
                        max_step_ms,
                    );
                }
                return start;
            }
        } else {
            let dist_to_start = (cur - start_f).max(0.0);
            if rem_dist < dist_to_start {
                let next = cur - rem_dist;
                if emit_haptics {
                    collect_segment_haptics(
                        anim,
                        targets,
                        tree,
                        haptics,
                        haptic_owners,
                        cur as f32,
                        next as f32,
                        true,
                        inc_start,
                        true,
                        abs_speed,
                        elapsed_ms as f32,
                        max_step_ms,
                    );
                }
                return next as f32;
            }
            let consumed_dt = dist_to_start / speed_f;
            if emit_haptics {
                collect_segment_haptics(
                    anim,
                    targets,
                    tree,
                    haptics,
                    haptic_owners,
                    cur as f32,
                    start,
                    true,
                    inc_start,
                    true,
                    abs_speed,
                    elapsed_ms as f32,
                    max_step_ms,
                );
            }
            elapsed_ms += consumed_dt * 1000.0;
            rem_dist = (rem_dist - dist_to_start).max(0.0);
            cur = end_f;
            inc_start = true;
            if suppress_boundary_wrap && rem_dist <= 1e-5 {
                return end;
            }
            if rem_dist <= 1e-9 {
                if emit_haptics && !suppress_boundary_wrap {
                    collect_segment_haptics(
                        anim,
                        targets,
                        tree,
                        haptics,
                        haptic_owners,
                        end,
                        end,
                        true,
                        true,
                        false,
                        abs_speed,
                        elapsed_ms as f32,
                        max_step_ms,
                    );
                }
                return end;
            }
        }
    }

    // Fallback when >64 wraps occur in a single massive dt: keep cursor exact.
    let wrapped = start_f + (rem_dist % span_f);
    if reverse {
        if (wrapped - start_f).abs() <= 1e-9 {
            end
        } else {
            (end_f - (wrapped - start_f)) as f32
        }
    } else {
        wrapped as f32
    }
}

/// If `cur_sid` has an eligible exit-time transition that will trigger within
/// `max_dt`, return the elapsed seconds until that exit target so haptic
/// sweeps stop cleanly at the exit boundary instead of leaking post-exit wraps.
#[allow(clippy::too_many_arguments)]
fn next_exit_time_dt(
    cur_sid: usize,
    prev_time: f32,
    eff_speed: f32,
    max_dt: f32,
    is_held: bool,
    sm_states: &[SmStateDef],
    sm_transitions: &[SmTransitionDef],
    sm_conditions: &[SmConditionDef],
    animations: &[AnimationDef],
    inputs: &[SmInputValue],
) -> Option<f32> {
    if is_held || max_dt <= 0.0 || eff_speed.abs() <= 1e-6 {
        return None;
    }
    let st = sm_states.get(cur_sid)?;
    let raw_end = prev_time + max_dt * eff_speed;
    let is_random = (st.flags & STATE_FLAG_RANDOM) != 0;
    let mut best_dt: Option<f32> = None;
    for &tr_idx in &st.transitions {
        let Some(tr) = sm_transitions.get(tr_idx) else {
            continue;
        };
        if tr.is_hold
            || (tr.flags & TRANSITION_FLAG_DISABLED) != 0
            || (tr.flags & TRANSITION_FLAG_ENABLE_EXIT_TIME) == 0
            || tr.state_to_idx.is_none()
        {
            continue;
        }
        let Some((exit_target, tr_speed)) = state_exit_target(st, tr, animations) else {
            continue;
        };
        let reached = if tr_speed >= 0.0 {
            raw_end + 1e-5 >= exit_target
        } else {
            raw_end - 1e-5 <= exit_target
        };
        if !reached {
            continue;
        }
        let all_met = tr.conditions.iter().all(|&cidx| {
            sm_conditions
                .get(cidx)
                .is_some_and(|c| eval_condition(c, inputs))
        });
        if !all_met {
            continue;
        }
        let dt_to_exit = ((exit_target - prev_time) / eff_speed).clamp(0.0, max_dt);
        if is_random {
            if tr.random_weight > 0 {
                best_dt = Some(best_dt.map_or(dt_to_exit, |prev| prev.min(dt_to_exit)));
            }
        } else {
            return Some(dt_to_exit);
        }
    }
    best_dt
}

#[allow(clippy::too_many_arguments)]
fn transition_layer_haptic_owner(
    layer: &mut SmLayerRuntime,
    trailing_haptic_owners: &mut Vec<TrailingHapticOwner>,
    prev: Option<usize>,
    tr: &SmTransitionDef,
    at_time: f32,
    sm_states: &[SmStateDef],
    animations: &[AnimationDef],
    haptics: &mut HapticQueue,
) {
    if layer.haptic_owners.is_empty() {
        return;
    }
    let natural = is_natural_completion(prev, tr, at_time, sm_states, animations);
    for entry in layer.haptic_owners.drain(..) {
        if natural {
            if let Some(expires_at_sec) = haptics.owner_expires_at(entry.owner_id) {
                trailing_haptic_owners.push(TrailingHapticOwner {
                    owner_id: entry.owner_id,
                    owner_node: entry.owner_node,
                    expires_at_sec,
                });
            }
        } else {
            haptics.stop_owner(entry.owner_id);
        }
    }
}

/// Sweep an animation's `TrackKind::Haptic` tracks over `seg_dt` seconds,
/// threading exact `step_elapsed_ms` across OneShot, Loop wraps, and PingPong
/// (`alternate`) turnarounds.
#[allow(clippy::too_many_arguments)]
fn sweep_animation_haptics(
    anim: &AnimationDef,
    targets: &[Option<NodeIdx>],
    tree: &TreeTable,
    haptics: &mut HapticQueue,
    haptic_owners: &mut Vec<ActiveHapticOwner>,
    prev_time: f32,
    initial_dir: f32,
    abs_speed: f32,
    unfolded_pingpong: bool,
    suppress_boundary_wrap: bool,
    seg_dt: f32,
    step_elapsed_ms: f32,
    max_step_ms: f32,
    entered_fresh: bool,
) {
    let start = anim.start_seconds();
    let end = anim.end_seconds();
    let span = (end - start).max(0.0);

    // Zero-dt initial mount/entry step: sweep only the starting boundary once.
    if seg_dt <= 1e-7 || abs_speed <= 1e-6 {
        if entered_fresh {
            let (at_time, reverse) = if unfolded_pingpong && span > 0.0 {
                unfolded_pingpong_state(prev_time, start, end, span, initial_dir)
            } else {
                (prev_time, initial_dir < 0.0)
            };
            collect_segment_haptics(
                anim,
                targets,
                tree,
                haptics,
                haptic_owners,
                at_time,
                at_time,
                reverse,
                true,
                false,
                abs_speed,
                step_elapsed_ms,
                max_step_ms,
            );
        }
        return;
    }

    match anim.loop_mode {
        LoopMode::OneShot => {
            let reverse = initial_dir < 0.0;
            let raw_end = if reverse {
                (prev_time - seg_dt * abs_speed).max(start)
            } else {
                (prev_time + seg_dt * abs_speed).min(end)
            };
            collect_segment_haptics(
                anim,
                targets,
                tree,
                haptics,
                haptic_owners,
                prev_time,
                raw_end,
                reverse,
                entered_fresh,
                true,
                abs_speed,
                step_elapsed_ms,
                max_step_ms,
            );
        }
        LoopMode::Loop => {
            let _ = step_loop_cursor_and_haptics(
                anim,
                targets,
                tree,
                haptics,
                haptic_owners,
                prev_time,
                initial_dir < 0.0,
                abs_speed,
                true,
                suppress_boundary_wrap,
                seg_dt,
                step_elapsed_ms,
                max_step_ms,
                entered_fresh,
            );
        }
        LoopMode::PingPong => {
            if span <= 1e-7 {
                if entered_fresh {
                    collect_segment_haptics(
                        anim,
                        targets,
                        tree,
                        haptics,
                        haptic_owners,
                        start,
                        start,
                        initial_dir < 0.0,
                        true,
                        false,
                        abs_speed,
                        step_elapsed_ms,
                        max_step_ms,
                    );
                }
                return;
            }
            let (mut cur_time, mut reverse) = if unfolded_pingpong {
                unfolded_pingpong_state(prev_time, start, end, span, initial_dir)
            } else {
                (prev_time, initial_dir < 0.0)
            };
            let mut rem_dt = seg_dt;
            let mut elapsed_ms = step_elapsed_ms;
            let mut inc_start = entered_fresh;

            for _ in 0..64 {
                if !reverse {
                    let dist_to_end = (end - cur_time).max(0.0);
                    let step_dist = rem_dt * abs_speed;
                    if step_dist <= dist_to_end + 1e-6 {
                        collect_segment_haptics(
                            anim,
                            targets,
                            tree,
                            haptics,
                            haptic_owners,
                            cur_time,
                            (cur_time + step_dist).min(end),
                            false,
                            inc_start,
                            true,
                            abs_speed,
                            elapsed_ms,
                            max_step_ms,
                        );
                        break;
                    }
                    let consumed_dt = dist_to_end / abs_speed;
                    collect_segment_haptics(
                        anim,
                        targets,
                        tree,
                        haptics,
                        haptic_owners,
                        cur_time,
                        end,
                        false,
                        inc_start,
                        true,
                        abs_speed,
                        elapsed_ms,
                        max_step_ms,
                    );
                    elapsed_ms += consumed_dt * 1000.0;
                    rem_dt = (rem_dt - consumed_dt).max(0.0);
                    cur_time = end;
                    reverse = true;
                    inc_start = false;
                    if rem_dt <= 1e-7 {
                        break;
                    }
                } else {
                    let dist_to_start = (cur_time - start).max(0.0);
                    let step_dist = rem_dt * abs_speed;
                    if step_dist <= dist_to_start + 1e-6 {
                        collect_segment_haptics(
                            anim,
                            targets,
                            tree,
                            haptics,
                            haptic_owners,
                            cur_time,
                            (cur_time - step_dist).max(start),
                            true,
                            inc_start,
                            true,
                            abs_speed,
                            elapsed_ms,
                            max_step_ms,
                        );
                        break;
                    }
                    let consumed_dt = dist_to_start / abs_speed;
                    collect_segment_haptics(
                        anim,
                        targets,
                        tree,
                        haptics,
                        haptic_owners,
                        cur_time,
                        start,
                        true,
                        inc_start,
                        true,
                        abs_speed,
                        elapsed_ms,
                        max_step_ms,
                    );
                    elapsed_ms += consumed_dt * 1000.0;
                    rem_dt = (rem_dt - consumed_dt).max(0.0);
                    cur_time = start;
                    reverse = false;
                    inc_start = false;
                    if rem_dt <= 1e-7 {
                        break;
                    }
                }
            }
        }
    }
}

#[inline]
fn unfolded_pingpong_state(
    prev_time: f32,
    start: f32,
    end: f32,
    span: f32,
    speed_dir: f32,
) -> (f32, bool) {
    let u = (prev_time - start).rem_euclid(2.0 * span);
    if speed_dir >= 0.0 {
        if u < span - 1e-6 {
            (start + u, false)
        } else {
            (end - (u - span), true)
        }
    } else if u <= 1e-6 {
        (start, false)
    } else if u <= span + 1e-6 {
        (start + u, true)
    } else {
        (end - (u - span), false)
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_segment_haptics(
    anim: &AnimationDef,
    targets: &[Option<NodeIdx>],
    tree: &TreeTable,
    haptics: &mut HapticQueue,
    haptic_owners: &mut Vec<ActiveHapticOwner>,
    seg_start: f32,
    seg_end: f32,
    reverse: bool,
    include_start: bool,
    include_end: bool,
    abs_speed: f32,
    step_elapsed_ms: f32,
    max_step_ms: f32,
) {
    const EPS: f32 = 1e-5;
    let moved = (seg_end - seg_start).abs() > 1e-7;
    if !include_start && !moved {
        return;
    }
    let fps = anim.fps.max(1) as f32;
    let clamp_max = max_step_ms.max(0.0);

    for track in &anim.tracks {
        if track.kind != TrackKind::Haptic {
            continue;
        }
        let Some(Some(host_node)) = targets.get(track.slot as usize).copied() else {
            continue;
        };
        if !anim.has_visibility_tracks && !is_haptic_owner_visible(tree, host_node) {
            continue;
        }
        let start = track.range.start as usize;
        let end = track.range.end as usize;
        let count = end.saturating_sub(start);
        for offset in 0..count {
            let idx = if reverse {
                end - 1 - offset
            } else {
                start + offset
            };
            let kf_sec = anim.kf_frames[idx] as f32 / fps;
            let hit = if include_start && (kf_sec - seg_start).abs() <= EPS {
                true
            } else if !moved {
                false
            } else if reverse {
                let lower_ok = if include_end {
                    kf_sec >= seg_end - EPS
                } else {
                    kf_sec > seg_end + EPS
                };
                lower_ok && kf_sec < seg_start - EPS
            } else {
                let upper_ok = if include_end {
                    kf_sec <= seg_end + EPS
                } else {
                    kf_sec < seg_end - EPS
                };
                kf_sec > seg_start + EPS && upper_ok
            };
            if !hit {
                continue;
            }
            if anim.has_visibility_tracks
                && !is_haptic_owner_visible_at_frame(anim, targets, tree, host_node, anim.kf_frames[idx])
            {
                continue;
            }
            let intensity = anim.kf_haptic_intensity[idx];
            if !intensity.is_finite() || intensity <= 0.0 {
                continue;
            }
            let owner_id = if let Some(existing) = haptic_owners
                .iter()
                .find(|entry| entry.owner_node == host_node)
            {
                existing.owner_id
            } else {
                let id = haptics.alloc_owner();
                haptic_owners.push(ActiveHapticOwner {
                    owner_id: id,
                    owner_node: host_node,
                });
                id
            };
            let rel_sec = if abs_speed > 1e-6 {
                (kf_sec - seg_start).abs() / abs_speed
            } else {
                0.0
            };
            let eval_offset_ms = (step_elapsed_ms + rel_sec * 1000.0).clamp(0.0, clamp_max);
            haptics.queue_pulse(
                owner_id,
                eval_offset_ms,
                anim.kf_haptic_duration_ms[idx],
                intensity,
            );
        }
    }
}

#[inline]
fn lerp_motion_value(a: MotionValue, b: MotionValue, mix: f32) -> MotionValue {
    match (a, b) {
        (MotionValue::Number(x), MotionValue::Number(y)) => MotionValue::Number(x + (y - x) * mix),
        (MotionValue::Color(c0), MotionValue::Color(c1)) => {
            MotionValue::Color(color_lerp(c0, c1, mix))
        }
        (_, other) if mix >= 0.5 => other,
        (first, _) => first,
    }
}

/// Exact ARGB color interpolation matching Rive's `color_lerp`.
#[inline]
pub fn color_lerp(from: ColorInt, to: ColorInt, mix: f32) -> ColorInt {
    let f = mix.clamp(0.0, 1.0);
    let lerp_ch = |shift: u32| -> u32 {
        let a = ((from >> shift) & 0xFF) as f32;
        let b = ((to >> shift) & 0xFF) as f32;
        ((a + (b - a) * f).round().clamp(0.0, 255.0)) as u32
    };
    (lerp_ch(24) << 24) | (lerp_ch(16) << 16) | (lerp_ch(8) << 8) | lerp_ch(0)
}

/// Solve for the cubic Bezier parameter `t` in `[0, 1]` where `B_x(t) = x`.
pub fn solve_cubic_bezier_t(x1: f32, x2: f32, x: f32) -> f32 {
    let ax = 3.0 * x1 - 3.0 * x2 + 1.0;
    let bx = 3.0 * x2 - 6.0 * x1;
    let cx = 3.0 * x1;
    let sample_x = |t: f32| ((ax * t + bx) * t + cx) * t;
    let slope_x = |t: f32| (3.0 * ax * t + 2.0 * bx) * t + cx;

    let mut t = x;
    for _ in 0..8 {
        let err = sample_x(t) - x;
        if err.abs() < 1e-6 {
            break;
        }
        let d = slope_x(t);
        if d.abs() < 1e-6 {
            break;
        }
        t -= err / d;
    }
    if !(0.0..=1.0).contains(&t) || (sample_x(t) - x).abs() > 1e-4 {
        let (mut lo, mut hi) = (0.0f32, 1.0f32);
        t = x;
        for _ in 0..24 {
            let sx = sample_x(t);
            if (sx - x).abs() < 1e-6 {
                break;
            }
            if sx < x {
                lo = t;
            } else {
                hi = t;
            }
            t = 0.5 * (lo + hi);
        }
    }
    t
}

/// Cubic Bezier timing curve `B_y(t)` where `B_x(t) = x`, matching Rive's
/// `CubicInterpolatorSolver` (Newton-Raphson with bisection fallback).
pub fn cubic_bezier_ease(x1: f32, y1: f32, x2: f32, y2: f32, x: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    if (x1 - y1).abs() < 1e-6 && (x2 - y2).abs() < 1e-6 {
        return x;
    }
    let t = solve_cubic_bezier_t(x1, x2, x);
    let ay = 3.0 * y1 - 3.0 * y2 + 1.0;
    let by = 3.0 * y2 - 6.0 * y1;
    let cy = 3.0 * y1;
    ((ay * t + by) * t + cy) * t
}

/// Rive `CubicValueInterpolator`: `y1` and `y2` are absolute property value
/// control points between `from` (`P0`) and `to` (`P3`).
pub fn cubic_bezier_value(x1: f32, y1: f32, x2: f32, y2: f32, from: f32, to: f32, x: f32) -> f32 {
    if x <= 0.0 {
        return from;
    }
    if x >= 1.0 {
        return to;
    }
    let t = solve_cubic_bezier_t(x1, x2, x);
    let a = to + 3.0 * (y1 - y2) - from;
    let b = 3.0 * (y2 - 2.0 * y1 + from);
    let c = 3.0 * (y1 - from);
    ((a * t + b) * t + c) * t + from
}

/// Elastic easing matching Rive's `ElasticEase` / `ElasticInterpolator` (`0=In, 1=Out, 2=InOut`).
pub fn elastic_ease(easing: u8, amplitude: f32, period: f32, factor: f32) -> f32 {
    if factor <= 0.0 {
        return 0.0;
    }
    if factor >= 1.0 {
        return 1.0;
    }
    let p = if period == 0.0 { 0.5 } else { period };
    let phase_shift = if amplitude < 1.0 {
        p / 4.0
    } else {
        (p / std::f32::consts::TAU) * (1.0 / amplitude).asin()
    };
    let actual_amplitude = |time: f32| -> f32 {
        if amplitude < 1.0 {
            let threshold = phase_shift.abs();
            let absolute_time = time.abs();
            if absolute_time < threshold {
                let ratio = absolute_time / threshold;
                return amplitude * ratio + (1.0 - ratio);
            }
        }
        amplitude
    };
    match easing {
        0 => {
            let time = factor - 1.0;
            let a = actual_amplitude(time);
            -(a * 2.0f32.powf(10.0 * time)
                * ((-time - phase_shift) * std::f32::consts::TAU / p).sin())
        }
        2 => {
            let time = factor * 2.0 - 1.0;
            let a = actual_amplitude(time);
            if time < 0.0 {
                -0.5 * a
                    * 2.0f32.powf(10.0 * time)
                    * ((-time - phase_shift) * std::f32::consts::TAU / p).sin()
            } else {
                0.5 * (a
                    * 2.0f32.powf(-10.0 * time)
                    * ((time - phase_shift) * std::f32::consts::TAU / p).sin())
                    + 1.0
            }
        }
        _ => {
            let a = actual_amplitude(factor);
            a * 2.0f32.powf(-10.0 * factor)
                * ((factor - phase_shift) * std::f32::consts::TAU / p).sin()
                + 1.0
        }
    }
}

const SPRING_REST_TOLERANCE: f64 = 1e-3;
const SPRING_CRITICAL_REST: f64 = 9.233_413_476_451_586;
const SPRING_CRITICAL_EPS: f64 = 1e-4;
pub const SPRING_MAX_SETTLE_S: f64 = 10.0;

/// Derive `(omega0, zeta)` from physics spring parameters `(stiffness, damping, mass)`.
pub fn spring_params_from_physics(stiffness: f32, damping: f32, mass: f32) -> (f64, f64) {
    let k = (stiffness as f64).max(1e-6);
    let m = (mass as f64).max(1e-6);
    let c = (damping as f64).max(0.0);
    let w = (k / m).sqrt();
    let z = c / (2.0 * (k * m).sqrt());
    (w, z)
}

/// Derive `(omega0, zeta)` from duration-and-bounce spring parameters matching `spring_evaluate`.
pub fn spring_params_from_bounce(duration_sec: f64, bounce: f64) -> (f64, f64) {
    let dur = duration_sec.max(1e-4);
    let b = bounce.clamp(-0.999, 0.999);
    let z = if b >= 0.0 {
        (1.0 - b).clamp(1e-3, 1e3)
    } else {
        (1.0 / (1.0 + b)).clamp(1e-3, 1e3)
    };
    let w = oscillator_rest(1.0, z) / dur;
    (w, z)
}

/// Analytical 3-regime damped harmonic oscillator IVP solver.
///
/// Solves `x'' + 2 * zeta * omega0 * x' + omega0^2 * x = 0` with initial
/// displacement `x(0) = x0` and initial velocity `x'(0) = v0`, returning
/// `(x(t), v(t))` at elapsed time `t >= 0` in seconds.
pub fn spring_eval_ivp(omega0: f64, zeta: f64, x0: f64, v0: f64, t: f64) -> (f64, f64) {
    if !t.is_finite() || t <= 0.0 || !omega0.is_finite() || omega0 <= 0.0 {
        return (x0, v0);
    }
    let z = if zeta.is_finite() && zeta >= 0.0 {
        zeta
    } else {
        1.0
    };
    if z < 1.0 - SPRING_CRITICAL_EPS {
        // Underdamped: zeta < 1
        let wd = omega0 * (1.0 - z * z).sqrt();
        let a = x0;
        let b = (v0 + z * omega0 * x0) / wd;
        let decay = (-z * omega0 * t).exp();
        let (sin_wt, cos_wt) = (wd * t).sin_cos();
        let x = decay * (a * cos_wt + b * sin_wt);
        let v = decay * ((b * wd - z * omega0 * a) * cos_wt - (a * wd + z * omega0 * b) * sin_wt);
        (x, v)
    } else if z > 1.0 + SPRING_CRITICAL_EPS {
        // Overdamped: zeta > 1 (exp_m1-stabilized near zeta -> 1+)
        let s = (z * z - 1.0).sqrt();
        let r1 = omega0 / (z + s);
        let gap = 2.0 * omega0 * s;
        let r2 = r1 + gap;
        let e1 = (-r1 * t).exp();
        let em = (-gap * t).exp_m1();
        let k = (r1 * x0 + v0) / gap;
        let x = e1 * (x0 - k * em);
        let v = e1 * (v0 + r2 * k * em);
        (x, v)
    } else {
        // Critically damped: |zeta - 1| <= 1e-4
        let a = x0;
        let b = v0 + omega0 * x0;
        let decay = (-omega0 * t).exp();
        let x = decay * (a + b * t);
        let v = decay * (v0 - omega0 * b * t);
        (x, v)
    }
}

/// Conservative rest time in seconds for an IVP damped harmonic oscillator
/// to satisfy `|x(tau)| < 1e-3` and `|v(tau)| < 1e-3` for all `tau >= t`,
/// bounded by [`SPRING_MAX_SETTLE_S`].
pub fn spring_ivp_rest_time(omega0: f64, zeta: f64, x0: f64, v0: f64) -> f64 {
    if x0.abs() < SPRING_REST_TOLERANCE && v0.abs() < SPRING_REST_TOLERANCE {
        return 0.0;
    }
    if !omega0.is_finite() || omega0 <= 0.0 || !zeta.is_finite() || zeta <= 0.0 {
        return SPRING_MAX_SETTLE_S;
    }
    let tol = SPRING_REST_TOLERANCE;
    if zeta < 1.0 - SPRING_CRITICAL_EPS {
        let wd = omega0 * (1.0 - zeta * zeta).sqrt();
        let a = x0;
        let b = (v0 + zeta * omega0 * x0) / wd;
        let env_x = a.hypot(b);
        let env_v = (b * wd - zeta * omega0 * a).hypot(a * wd + zeta * omega0 * b);
        let m = env_x.max(env_v);
        if m <= tol {
            return 0.0;
        }
        ((m / tol).ln() / (zeta * omega0)).clamp(0.0, SPRING_MAX_SETTLE_S)
    } else if zeta > 1.0 + SPRING_CRITICAL_EPS {
        let s = (zeta * zeta - 1.0).sqrt();
        let r1 = omega0 / (zeta + s);
        let gap = 2.0 * omega0 * s;
        let r2 = r1 + gap;
        let c2 = -(r1 * x0 + v0) / gap;
        let c1 = x0 - c2;
        let env_at = |t: f64| -> f64 {
            let e1 = (-r1 * t).exp();
            let e2 = (-r2 * t).exp();
            let bx = c1.abs() * e1 + c2.abs() * e2;
            let bv = (r1 * c1.abs()) * e1 + (r2 * c2.abs()) * e2;
            bx.max(bv)
        };
        if env_at(0.0) <= tol {
            return 0.0;
        }
        let m = (c1.abs() + c2.abs()).max(r1 * c1.abs() + r2 * c2.abs());
        let mut hi = ((m / tol).ln() / r1).clamp(0.0, SPRING_MAX_SETTLE_S);
        let mut lo = 0.0;
        for _ in 0..32 {
            let mid = 0.5 * (lo + hi);
            if env_at(mid) <= tol {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        hi
    } else {
        let a = x0.abs();
        let b = (v0 + omega0 * x0).abs();
        let env_at = |t: f64| -> f64 {
            let decay = (-omega0 * t).exp();
            let bx = decay * (a + b * t);
            let bv = decay * (v0.abs() + omega0 * b * t);
            bx.max(bv)
        };
        if env_at(0.0) <= tol {
            return 0.0;
        }
        // Find an upper bracket past the peak where env_at(hi) <= tol.
        let mut hi = (1.0 / omega0).max(0.05);
        while hi < SPRING_MAX_SETTLE_S && env_at(hi) > tol {
            hi = (hi * 2.0).min(SPRING_MAX_SETTLE_S);
        }
        if env_at(hi) > tol {
            return SPRING_MAX_SETTLE_S;
        }
        let mut lo = 0.0;
        for _ in 0..32 {
            let mid = 0.5 * (lo + hi);
            if env_at(mid) <= tol {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        hi
    }
}

/// Exact 64-bit damped harmonic oscillator rest time (matches `spring_interpolator.rs`).
pub fn spring_rest_time(stiffness: f32, damping: f32, mass: f32) -> f64 {
    let (w, z) = spring_params_from_physics(stiffness, damping, mass);
    oscillator_rest(w, z)
}

fn oscillator_remaining(w: f64, z: f64, t: f64) -> f64 {
    spring_eval_ivp(w, z, 1.0, 0.0, t).0
}

fn oscillator_rest(w: f64, z: f64) -> f64 {
    if !(w > 0.0 && z > 0.0) || !w.is_finite() || !z.is_finite() {
        return f64::INFINITY;
    }
    let below = 1.0 - z * z;
    if z < 1.0 && below > 0.0 {
        let reach = 1.0 / below.sqrt();
        SPRING_CRITICAL_REST.min((reach / SPRING_REST_TOLERANCE).ln()) / (z * w)
    } else if z > 1.0 && -below > 0.0 {
        let s = (-below).sqrt();
        let a = w / (z + s);
        let gap = 2.0 * w * s;
        let reach = (a + gap) / gap;
        let mut t = SPRING_CRITICAL_REST.min((reach / SPRING_REST_TOLERANCE).ln()) / a;
        for _ in 0..64 {
            let slope = a * (a + gap) / gap * (-a * t).exp() * (-gap * t).exp_m1();
            if !(slope < 0.0) {
                break;
            }
            let step = (oscillator_remaining(w, z, t) - SPRING_REST_TOLERANCE) / slope;
            t -= step;
            if step.abs() <= t * 1e-15 {
                break;
            }
        }
        t
    } else {
        SPRING_CRITICAL_REST / w
    }
}

/// Evaluate Nuxie's `SpringInterpolator` in either duration (`stiffness <= 0`) or
/// real-time physics (`stiffness > 0`) form, matching `spring_interpolator.rs`.
pub fn spring_evaluate(
    bounce: f32,
    stiffness: f32,
    damping: f32,
    mass: f32,
    factor: f32,
    duration_sec: f32,
) -> f32 {
    if factor <= 0.0 {
        return 0.0;
    }
    if stiffness > 0.0 {
        let k = stiffness as f64;
        let m = (mass as f64).max(1e-6);
        let c = (damping as f64).max(0.0);
        let w = (k / m).sqrt();
        let z = c / (2.0 * (k * m).sqrt());
        let t = (factor as f64) * (duration_sec.max(0.0) as f64);
        if t >= oscillator_rest(w, z) {
            return 1.0;
        }
        (1.0 - oscillator_remaining(w, z, t)) as f32
    } else {
        if factor >= 1.0 {
            return 1.0;
        }
        let b = (bounce as f64).clamp(-0.999, 0.999);
        let z = if b >= 0.0 {
            (1.0 - b).clamp(1e-3, 1e3)
        } else {
            (1.0 / (1.0 + b)).clamp(1e-3, 1e3)
        };
        let rest = oscillator_rest(1.0, z);
        let end_val = 1.0 - oscillator_remaining(1.0, z, rest);
        let val = 1.0 - oscillator_remaining(1.0, z, (factor as f64) * rest);
        if end_val.abs() > 1e-12 {
            (val / end_val) as f32
        } else {
            factor
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elastic_ease_matches_rive_sign_and_sub_unit_amplitude() {
        // Rive ElasticEase::ease_in(100, 0.3) just after factor=0 starts negative (~ -0.084).
        let just_after = elastic_ease(0, 100.0, 0.3, 0.001 / 60.0);
        assert!(
            just_after < -0.05 && just_after > -0.15,
            "expected negative initial elastic-in ring matching Rive ElasticEase, got {just_after}"
        );
        // Elastic-in-out first half mirrors elastic-in sign at factor=0.001.
        let in_out_start = elastic_ease(2, 100.0, 0.3, 0.0005 / 60.0);
        assert!(
            in_out_start < -0.02,
            "expected negative elastic-in-out first half, got {in_out_start}"
        );
        // Sub-unit amplitude smoothly blends near 0 without clamping to 1.0.
        let sub_out = elastic_ease(1, 0.5, 0.4, 0.2);
        let unit_out = elastic_ease(1, 1.0, 0.4, 0.2);
        assert!(
            (sub_out - unit_out).abs() > 1e-3,
            "sub-unit amplitude must differ from unit amplitude ({sub_out} vs {unit_out})"
        );
    }

    #[test]
    fn advanceable_state_speed_rejects_non_finite() {
        let mut table = MotionTable::new();
        assert!(table.create_part(1, MotionPart::StateMachine, None));
        assert!(table.create_part(2, MotionPart::SmLayer, Some(1)));
        assert!(table.create_part(3, MotionPart::AnimState, Some(2)));
        assert!(!table.set_part_property(
            3,
            PROP_ADVANCEABLE_STATE_SPEED,
            BorrowedValue::Number(f32::NAN),
        ));
        assert!(!table.set_part_property(
            3,
            PROP_ADVANCEABLE_STATE_SPEED,
            BorrowedValue::Number(f32::INFINITY),
        ));
        assert!(!table.set_part_property(
            3,
            PROP_ADVANCEABLE_STATE_SPEED,
            BorrowedValue::Number(f32::NEG_INFINITY),
        ));
        assert!(table.set_part_property(
            3,
            PROP_ADVANCEABLE_STATE_SPEED,
            BorrowedValue::Number(2.5),
        ));
        assert_eq!(table.sm_states[0].speed, 2.5);
    }

    #[test]
    fn property_transition_index_tracks_rekey_override_silence_and_retire() {
        let mut table = MotionTable::new();
        let target = NodeIdx(10);
        let other = NodeIdx(11);
        let id_a = table.alloc_property_transition(NodeIdx(100), target, 0);
        let id_b = table.alloc_property_transition(NodeIdx(101), target, 0);
        assert!(!table.has_property_transition_for(target, 18));
        assert!(!table.has_property_transition_for(other, 18));

        // Activate both specs on property 18; highest slot id (`id_b`) wins.
        assert!(table.set_property_transition_property(
            id_a,
            PROP_PROP_TRANSITION_KEY,
            BorrowedValue::Unsigned(18),
        ));
        assert!(table.set_property_transition_property(
            id_a,
            PROP_PROP_TRANSITION_DURATION,
            BorrowedValue::Number(0.2),
        ));
        assert!(table.set_property_transition_property(
            id_b,
            PROP_PROP_TRANSITION_KEY,
            BorrowedValue::Unsigned(18),
        ));
        assert!(table.set_property_transition_property(
            id_b,
            PROP_PROP_TRANSITION_DURATION,
            BorrowedValue::Number(0.5),
        ));
        assert!(table.has_property_transition_for(target, 18));
        assert!(!table.has_property_transition_for(other, 18));

        let started = table.try_start_property_transition(
            target,
            18,
            TransitionValue::Number(0.0),
            TransitionValue::Number(1.0),
            1,
            false,
            true,
        );
        assert_eq!(started, Some(TransitionValue::Number(0.0)));
        assert_eq!(table.running_prop_transitions[0].duration, 0.5);

        // Retiring `id_b` falls back cleanly to `id_a`.
        table.retire_property_transition(id_b);
        assert!(table.has_property_transition_for(target, 18));
        let started_a = table.try_start_property_transition(
            target,
            18,
            TransitionValue::Number(0.0),
            TransitionValue::Number(1.0),
            2,
            false,
            true,
        );
        assert_eq!(started_a, Some(TransitionValue::Number(0.0)));
        assert_eq!(table.running_prop_transitions[0].duration, 0.2);

        // Silencing `id_a` (`propertyKey = 0`) removes `(target, 18)` from the index.
        assert!(table.set_property_transition_property(
            id_a,
            PROP_PROP_TRANSITION_KEY,
            BorrowedValue::Unsigned(0),
        ));
        assert!(!table.has_property_transition_for(target, 18));
        assert_eq!(
            table.try_start_property_transition(
                target,
                18,
                TransitionValue::Number(0.0),
                TransitionValue::Number(1.0),
                3,
                false,
                true,
            ),
            None
        );

        // Re-keying `id_a` to another property re-indexes cleanly.
        assert!(table.set_property_transition_property(
            id_a,
            PROP_PROP_TRANSITION_KEY,
            BorrowedValue::Unsigned(37),
        ));
        assert!(table.has_property_transition_for(target, 37));
        table.retire_property_transition(id_a);
        assert!(!table.has_property_transition_for(target, 37));
    }

    /// A machine playing as motion 100: it waits two seconds, then plays for
    /// three, or round and round when `forever`.
    fn waits_then_plays(forever: bool) -> MotionTable {
        const ANIMATIONS: [(CommandId, u32); 2] = [(1, 120), (2, 180)];
        const ENTRY: CommandId = 12;
        const STATES: [CommandId; 2] = [14, 15];
        let mut table = MotionTable::new();
        for (id, frames) in ANIMATIONS {
            assert!(table.create_part(id, MotionPart::Animation, None));
            for (property, value) in [
                (PROP_ANIM_FPS, 60),
                (PROP_ANIM_DURATION, frames),
                (PROP_ANIM_LOOP, u32::from(forever && id == 2)),
            ] {
                assert!(table.set_part_property(id, property, BorrowedValue::Unsigned(value)));
            }
        }
        assert!(table.create_part(10, MotionPart::StateMachine, None));
        assert!(table.create_part(11, MotionPart::SmLayer, Some(10)));
        assert!(table.create_part(ENTRY, MotionPart::EntryState, Some(11)));
        for (state, (animation, _)) in STATES.into_iter().zip(ANIMATIONS) {
            assert!(table.create_part(state, MotionPart::AnimState, Some(11)));
            assert!(table.set_part_property(
                state,
                PROP_ANIM_STATE_ANIMATION_ID,
                BorrowedValue::Id(crate::id::ObjectRef::Id(animation)),
            ));
        }
        for (id, from, to) in [(16, ENTRY, STATES[0]), (17, STATES[0], STATES[1])] {
            assert!(table.create_part(id, MotionPart::Transition, Some(from)));
            assert!(table.set_part_property(
                id,
                PROP_TRANSITION_STATE_TO_ID,
                BorrowedValue::Id(crate::id::ObjectRef::Id(to)),
            ));
        }
        for (property, value) in [
            (
                PROP_TRANSITION_FLAGS,
                TRANSITION_FLAG_ENABLE_EXIT_TIME | TRANSITION_FLAG_EXIT_TIME_IS_PERCENTAGE,
            ),
            (PROP_TRANSITION_EXIT_TIME, 100),
        ] {
            assert!(table.set_part_property(17, property, BorrowedValue::Unsigned(value)));
        }
        assert!(table.play(100, 10, Vec::new(), None));
        table
    }

    #[test]
    fn seconds_to_end_counts_what_ends_and_leaves_loops_out() {
        let step = |table: &mut MotionTable, dt: f32| {
            let _ = table.advance(
                dt,
                &TreeTable::new(1),
                &mut HapticQueue::new(),
                |_, _| None,
                &mut Vec::new(),
                &mut Vec::new(),
            );
        };
        let near = |table: &MotionTable, seconds: f32| {
            let left = table.seconds_to_end().expect("something is still to end");
            assert!((left - seconds).abs() < 1e-3, "{left} is not {seconds}");
        };
        assert_eq!(MotionTable::new().seconds_to_end(), None);

        // The wait, then the play that starts as it ends, then nothing.
        let mut once = waits_then_plays(false);
        assert_eq!(once.seconds_to_end(), Some(0.0), "not begun");
        step(&mut once, 0.0);
        near(&once, 2.0);
        step(&mut once, 0.5);
        near(&once, 1.5);
        step(&mut once, 1.5);
        near(&once, 3.0);
        step(&mut once, 3.0);
        assert_eq!(once.seconds_to_end(), None);
        assert!(!once.has_active_time_motions());

        // The wait before a loop ends. The loop does not.
        let mut forever = waits_then_plays(true);
        step(&mut forever, 0.0);
        near(&forever, 2.0);
        step(&mut forever, 2.5);
        assert_eq!(forever.seconds_to_end(), None);
        assert!(forever.has_active_time_motions());

        // A property on its way to a new value, delay and all.
        let mut table = MotionTable::new();
        let id = table.alloc_property_transition(NodeIdx(100), NodeIdx(10), 0);
        for (property, value) in [
            (PROP_PROP_TRANSITION_KEY, BorrowedValue::Unsigned(18)),
            (PROP_PROP_TRANSITION_DURATION, BorrowedValue::Number(0.5)),
            (PROP_PROP_TRANSITION_DELAY, BorrowedValue::Number(0.25)),
        ] {
            assert!(table.set_property_transition_property(id, property, value));
        }
        let started = table.try_start_property_transition(
            NodeIdx(10),
            18,
            TransitionValue::Number(0.0),
            TransitionValue::Number(1.0),
            1,
            false,
            true,
        );
        assert!(started.is_some());
        near(&table, 0.75);
        step(&mut table, 0.75);
        assert_eq!(table.seconds_to_end(), None);
    }

    #[test]
    fn active_state_machine_states_reports_layer_name_and_authored_state_ordinal() {
        let mut table = MotionTable::new();
        assert!(table.create_part(1, MotionPart::Animation, None));
        assert!(table.create_part(2, MotionPart::Animation, None));
        assert!(table.create_part(10, MotionPart::StateMachine, None));
        assert!(table.set_part_property(10, PROP_ANIM_NAME, BorrowedValue::Text("Card::animator")));
        assert!(table.create_part(11, MotionPart::SmLayer, Some(10)));
        assert!(table.set_part_property(11, PROP_SM_COMPONENT_NAME, BorrowedValue::Text("main"),));
        assert!(table.create_part(12, MotionPart::EntryState, Some(11)));
        assert!(table.create_part(13, MotionPart::AnyState, Some(11)));
        assert!(table.create_part(14, MotionPart::AnimState, Some(11)));
        assert!(table.set_part_property(
            14,
            PROP_ANIM_STATE_ANIMATION_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(1)),
        ));
        assert!(table.create_part(15, MotionPart::AnimState, Some(11)));
        assert!(table.set_part_property(
            15,
            PROP_ANIM_STATE_ANIMATION_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(2)),
        ));
        assert!(table.create_part(16, MotionPart::Transition, Some(12)));
        assert!(table.set_part_property(
            16,
            PROP_TRANSITION_STATE_TO_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(15)),
        ));
        assert!(table.play(100, 10, Vec::new(), None));
        let tree = TreeTable::new(1);
        let mut haptics = HapticQueue::new();
        let mut writes = Vec::new();
        let mut exits = Vec::new();
        let _ = table.advance(
            1.0 / 60.0,
            &tree,
            &mut haptics,
            |_, _| None,
            &mut writes,
            &mut exits,
        );
        let active = table.active_state_machine_states();
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].motion_id, 100);
        assert_eq!(active[0].machine_name, "Card::animator");
        assert_eq!(active[0].layer_index, 0);
        assert_eq!(active[0].layer_name, "main");
        assert_eq!(active[0].authored_state_index, Some(1));
    }

    #[test]
    fn spring_ivp_three_regimes_match_boundary_and_derivative() {
        let cases = [
            // (omega0, zeta, x0, v0)
            (18.0, 0.5, 1.0, -4.5),     // underdamped
            (18.0, 1.0, 1.0, -4.5),     // critically damped
            (18.0, 1.00005, 1.0, -4.5), // near-critical boundary
            (18.0, 1.4, 1.0, -4.5),     // overdamped
            (18.0, 1.001, -0.6, 8.0),   // barely overdamped (exp_m1 stability)
        ];
        for (w, z, x0, v0) in cases {
            let (x_init, v_init) = spring_eval_ivp(w, z, x0, v0, 0.0);
            assert!((x_init - x0).abs() < 1e-12);
            assert!((v_init - v0).abs() < 1e-12);

            // Check numerical derivative at t = 0.05s matches analytical velocity.
            let t = 0.05;
            let h = 1e-6;
            let (xm, _) = spring_eval_ivp(w, z, x0, v0, t - h);
            let (xp, _) = spring_eval_ivp(w, z, x0, v0, t + h);
            let (_, v_exact) = spring_eval_ivp(w, z, x0, v0, t);
            let v_num = (xp - xm) / (2.0 * h);
            assert!(
                (v_exact - v_num).abs() < 1e-4,
                "derivative mismatch for w={w}, z={z}: exact={v_exact} num={v_num}"
            );

            // Check rest time actually satisfies |x| < 1e-3 and |v| < 1e-3.
            let rest = spring_ivp_rest_time(w, z, x0, v0);
            assert!(rest > 0.0 && rest <= SPRING_MAX_SETTLE_S);
            let (xr, vr) = spring_eval_ivp(w, z, x0, v0, rest);
            assert!(
                xr.abs() <= 1.05e-3 && vr.abs() <= 1.05e-3,
                "not at rest for w={w}, z={z}: rest={rest} xr={xr} vr={vr}"
            );
        }

        // Bounce helper produces finite positive omega0/zeta with exact continuity.
        let (w_b, z_b) = spring_params_from_bounce(0.4, 0.25);
        assert!(w_b > 0.0 && (z_b - 0.75).abs() < 1e-9);
    }

    #[test]
    fn spring_property_transition_retarget_preserves_live_velocity() {
        let mut table = MotionTable::new();
        let target = NodeIdx(5);
        let spec_node = NodeIdx(6);
        assert!(table.create_part(50, MotionPart::Spring, None));
        assert!(table.set_part_property(50, PROP_SPRING_STIFFNESS, BorrowedValue::Number(300.0)));
        assert!(table.set_part_property(50, PROP_SPRING_DAMPING, BorrowedValue::Number(26.0)));
        assert!(table.set_part_property(50, PROP_SPRING_MASS, BorrowedValue::Number(1.0)));
        let spec_id = table.alloc_property_transition(spec_node, target, 1);
        assert!(table.set_property_transition_property(
            spec_id,
            PROP_PROP_TRANSITION_KEY,
            BorrowedValue::Unsigned(100),
        ));
        assert!(table.set_property_transition_property(
            spec_id,
            PROP_PROP_TRANSITION_DURATION,
            BorrowedValue::Number(0.4),
        ));
        assert!(table.set_property_transition_property(
            spec_id,
            PROP_PROP_TRANSITION_INTERP_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(50)),
        ));

        // Start 0 -> 100
        let _ = table.try_start_property_transition(
            target,
            100,
            TransitionValue::Number(0.0),
            TransitionValue::Number(100.0),
            2,
            false,
            true,
        );
        let tree = TreeTable::new(1);
        let mut haptics = HapticQueue::new();
        let mut writes = Vec::new();
        let mut exits = Vec::new();
        let _ = table.advance(
            0.04,
            &tree,
            &mut haptics,
            |_, _| None,
            &mut writes,
            &mut exits,
        );
        let mid_val = match table.running_prop_transitions[0].current_value() {
            TransitionValue::Number(v) => v,
            _ => panic!("expected number"),
        };
        assert!(mid_val > 5.0 && mid_val < 95.0);

        // Retarget mid-flight back to 0: initial momentum must keep moving upward briefly!
        let _ = table.try_start_property_transition(
            target,
            100,
            TransitionValue::Number(mid_val),
            TransitionValue::Number(0.0),
            3,
            false,
            true,
        );
        writes.clear();
        let _ = table.advance(
            0.005,
            &tree,
            &mut haptics,
            |_, _| None,
            &mut writes,
            &mut exits,
        );
        let after_tiny_dt = match table.running_prop_transitions[0].current_value() {
            TransitionValue::Number(v) => v,
            _ => panic!("expected number"),
        };
        assert!(
            after_tiny_dt > mid_val,
            "expected positive carried velocity to overshoot past {mid_val}, got {after_tiny_dt}"
        );
    }

    #[test]
    fn reversed_work_area_bounds_do_not_panic() {
        let mut anim = AnimationDef::new();
        anim.fps = 60;
        anim.duration = 120;
        anim.enable_work_area = true;
        anim.work_start = 90;
        anim.work_end = 30;
        let start = anim.start_seconds();
        let end = anim.end_seconds();
        assert!(
            start <= end,
            "end_seconds ({end}) must be >= start_seconds ({start})"
        );
        assert_eq!(1.0f32.clamp(start, end), start);
        assert_eq!(anim.duration_seconds(), 0.0);
    }

    fn add_haptic_anim(
        table: &mut MotionTable,
        base_id: CommandId,
        fps: u32,
        duration_frames: u32,
        loop_mode: u32,
        speed: f32,
        target_slot: u32,
        pulses: &[(u32, u32, f32)],
    ) -> CommandId {
        let anim_id = base_id;
        assert!(table.create_part(anim_id, MotionPart::Animation, None));
        assert!(table.set_part_property(anim_id, PROP_ANIM_FPS, BorrowedValue::Unsigned(fps)));
        assert!(table.set_part_property(
            anim_id,
            PROP_ANIM_DURATION,
            BorrowedValue::Unsigned(duration_frames)
        ));
        assert!(table.set_part_property(
            anim_id,
            PROP_ANIM_LOOP,
            BorrowedValue::Unsigned(loop_mode)
        ));
        assert!(table.set_part_property(anim_id, PROP_ANIM_SPEED, BorrowedValue::Number(speed)));
        let ko_id = base_id + 1;
        assert!(table.create_part(ko_id, MotionPart::KeyedObject, Some(anim_id)));
        assert!(table.set_part_property(
            ko_id,
            PROP_KEYED_OBJECT_ID,
            BorrowedValue::Unsigned(target_slot)
        ));
        let kp_id = base_id + 2;
        assert!(table.create_part(kp_id, MotionPart::KeyedProperty, Some(ko_id)));
        assert!(table.set_part_property(
            kp_id,
            PROP_KEYED_PROPERTY_KEY,
            BorrowedValue::Unsigned(0)
        ));
        for (i, &(frame, dur_ms, intensity)) in pulses.iter().enumerate() {
            let kf_id = base_id + 3 + i as u64;
            assert!(table.create_part(kf_id, MotionPart::KeyFrameHaptic, Some(kp_id)));
            assert!(table.set_part_property(
                kf_id,
                PROP_KEYFRAME_FRAME,
                BorrowedValue::Unsigned(frame)
            ));
            assert!(table.set_part_property(
                kf_id,
                PROP_KEYFRAME_HAPTIC_DURATION_MS,
                BorrowedValue::Unsigned(dur_ms)
            ));
            assert!(table.set_part_property(
                kf_id,
                PROP_KEYFRAME_HAPTIC_INTENSITY,
                BorrowedValue::Number(intensity)
            ));
        }
        anim_id
    }

    #[test]
    fn haptic_loop_wrap_accumulates_substep_offsets_and_zero_ms_start() {
        use crate::haptic::EngineHapticCommandKind;
        let mut table = MotionTable::new();
        let tree = TreeTable::new(1);
        let mut haptics = HapticQueue::new();
        let anim_id = add_haptic_anim(
            &mut table,
            1,
            1000,
            100,
            1, // Loop
            1.0,
            0,
            &[(0, 3, 0.8), (5, 3, 0.6)],
        );
        assert!(table.play(100, anim_id, vec![Some(NodeIdx::ROOT)], None));

        let mut writes = Vec::new();
        let mut exits = Vec::new();
        // Initial dt=0 mount fires at==0ms once.
        haptics.advance_clock(0.0);
        let _ = table.advance(
            0.0,
            &tree,
            &mut haptics,
            |_, _| None,
            &mut writes,
            &mut exits,
        );
        let mount_cmds = haptics.take_pending();
        assert_eq!(mount_cmds.len(), 1);
        match &mount_cmds[0].kind {
            EngineHapticCommandKind::Pulses { pulses, .. } => {
                assert_eq!(pulses.len(), 1);
                assert!((pulses[0].eval_offset_ms - 0.0).abs() < 1e-4);
            }
            other => panic!("expected Pulses, got {other:?}"),
        }

        // Advance to 96ms: crosses 5ms (does not re-fire 0ms).
        haptics.advance_clock(0.096);
        let _ = table.advance(
            0.096,
            &tree,
            &mut haptics,
            |_, _| None,
            &mut writes,
            &mut exits,
        );
        let first_cmds = haptics.take_pending();
        assert_eq!(first_cmds.len(), 1);
        match &first_cmds[0].kind {
            EngineHapticCommandKind::Pulses { pulses, .. } => {
                assert_eq!(pulses.len(), 1);
                assert!((pulses[0].eval_offset_ms - 5.0).abs() < 1e-3);
            }
            other => panic!("expected Pulses, got {other:?}"),
        }

        // Advance 16ms across the 100ms wrap -> 0ms at 4.0ms, 5ms at 9.0ms.
        haptics.advance_clock(0.016);
        let _ = table.advance(
            0.016,
            &tree,
            &mut haptics,
            |_, _| None,
            &mut writes,
            &mut exits,
        );
        let wrap_cmds = haptics.take_pending();
        assert_eq!(wrap_cmds.len(), 1);
        match &wrap_cmds[0].kind {
            EngineHapticCommandKind::Pulses { pulses, .. } => {
                assert_eq!(pulses.len(), 2);
                assert!((pulses[0].eval_offset_ms - 4.0).abs() < 1e-3);
                assert!((pulses[1].eval_offset_ms - 9.0).abs() < 1e-3);
                assert_eq!(pulses[0].delay_ms, 0);
                assert_eq!(pulses[1].delay_ms, 2);
            }
            other => panic!("expected Pulses, got {other:?}"),
        }
    }

    #[test]
    fn haptic_speed_scaling_preserves_unrounded_fractional_eval_offsets() {
        use crate::haptic::EngineHapticCommandKind;
        let mut table = MotionTable::new();
        let tree = TreeTable::new(1);
        let mut haptics = HapticQueue::new();
        let anim_id = add_haptic_anim(
            &mut table,
            1,
            1000,
            100,
            0, // OneShot
            2.0,
            0,
            &[(2, 1, 0.7), (9, 1, 0.9)],
        );
        assert!(table.play(100, anim_id, vec![Some(NodeIdx::ROOT)], None));

        let mut writes = Vec::new();
        let mut exits = Vec::new();
        let dt = 1.0 / 60.0;
        haptics.advance_clock(dt);
        let _ = table.advance(
            dt,
            &tree,
            &mut haptics,
            |_, _| None,
            &mut writes,
            &mut exits,
        );
        let cmds = haptics.take_pending();
        assert_eq!(cmds.len(), 1);
        match &cmds[0].kind {
            EngineHapticCommandKind::Pulses { pulses, .. } => {
                assert_eq!(pulses.len(), 2);
                assert!((pulses[0].eval_offset_ms - 1.0).abs() < 1e-3);
                assert!((pulses[1].eval_offset_ms - 4.5).abs() < 1e-3);
            }
            other => panic!("expected Pulses, got {other:?}"),
        }
    }

    #[test]
    fn haptic_alternate_turnaround_accumulates_without_double_firing_endpoints() {
        use crate::haptic::EngineHapticCommandKind;
        let mut table = MotionTable::new();
        let tree = TreeTable::new(1);
        let mut haptics = HapticQueue::new();
        // 100ms PingPong with pulses at 0ms, 50ms, 100ms.
        let anim_id = add_haptic_anim(
            &mut table,
            1,
            1000,
            100,
            2, // PingPong
            1.0,
            0,
            &[(0, 3, 0.4), (50, 3, 0.7), (100, 3, 0.9)],
        );
        assert!(table.play(100, anim_id, vec![Some(NodeIdx::ROOT)], None));
        let mut writes = Vec::new();
        let mut exits = Vec::new();

        // Advance 60ms -> fires 0ms (at 0ms) and 50ms (at 50ms).
        haptics.advance_clock(0.060);
        let _ = table.advance(
            0.060,
            &tree,
            &mut haptics,
            |_, _| None,
            &mut writes,
            &mut exits,
        );
        let cmds1 = haptics.take_pending();
        match &cmds1[0].kind {
            EngineHapticCommandKind::Pulses { pulses, .. } => {
                assert_eq!(pulses.len(), 2);
                assert!((pulses[0].eval_offset_ms - 0.0).abs() < 1e-3);
                assert!((pulses[1].eval_offset_ms - 50.0).abs() < 1e-3);
            }
            other => panic!("expected Pulses, got {other:?}"),
        }

        // Advance 100ms (60->100->40): crosses 100ms ONCE (at 40ms) and 50ms on reverse (at 90ms).
        haptics.advance_clock(0.100);
        let _ = table.advance(
            0.100,
            &tree,
            &mut haptics,
            |_, _| None,
            &mut writes,
            &mut exits,
        );
        let cmds2 = haptics.take_pending();
        match &cmds2[0].kind {
            EngineHapticCommandKind::Pulses { pulses, .. } => {
                assert_eq!(pulses.len(), 2);
                assert!((pulses[0].eval_offset_ms - 40.0).abs() < 1e-2);
                assert!((pulses[1].eval_offset_ms - 90.0).abs() < 1e-2);
            }
            other => panic!("expected Pulses, got {other:?}"),
        }
    }

    #[test]
    fn haptic_sm_mid_step_delay_entry_and_natural_completion_vs_interruption() {
        use crate::haptic::EngineHapticCommandKind;
        let mut table = MotionTable::new();
        let tree = TreeTable::new(1);
        let mut haptics = HapticQueue::new();

        // waiting: 10ms empty; playing: 100ms with pulse at 0ms, 4ms, and terminal 100ms (duration 200ms);
        // restoring: 1ms empty; done: 1ms empty.
        let waiting_anim = add_haptic_anim(&mut table, 1, 1000, 10, 0, 1.0, 0, &[]);
        let playing_anim = add_haptic_anim(
            &mut table,
            20,
            1000,
            100,
            0,
            1.0,
            0,
            &[(0, 3, 0.5), (4, 3, 0.7), (100, 200, 0.9)],
        );
        let restoring_anim = add_haptic_anim(&mut table, 50, 1000, 1, 0, 1.0, 0, &[]);
        let done_anim = add_haptic_anim(&mut table, 60, 1000, 1, 0, 1.0, 0, &[]);

        // Build state machine: Entry -> waiting -> playing -> restoring -> done.
        assert!(table.create_part(100, MotionPart::StateMachine, None));
        assert!(table.create_part(101, MotionPart::SmLayer, Some(100)));
        assert!(table.create_part(102, MotionPart::EntryState, Some(101)));
        assert!(table.create_part(103, MotionPart::AnimState, Some(101)));
        assert!(table.set_part_property(
            103,
            PROP_ANIM_STATE_ANIMATION_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(waiting_anim))
        ));
        assert!(table.create_part(104, MotionPart::AnimState, Some(101)));
        assert!(table.set_part_property(
            104,
            PROP_ANIM_STATE_ANIMATION_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(playing_anim))
        ));
        assert!(table.create_part(105, MotionPart::AnimState, Some(101)));
        assert!(table.set_part_property(
            105,
            PROP_ANIM_STATE_ANIMATION_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(restoring_anim))
        ));
        assert!(table.create_part(106, MotionPart::AnimState, Some(101)));
        assert!(table.set_part_property(
            106,
            PROP_ANIM_STATE_ANIMATION_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(done_anim))
        ));

        // Entry -> waiting
        assert!(table.create_part(110, MotionPart::Transition, Some(102)));
        assert!(table.set_part_property(
            110,
            PROP_TRANSITION_STATE_TO_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(103))
        ));
        // waiting -> playing at exit_time 100%
        assert!(table.create_part(111, MotionPart::Transition, Some(103)));
        assert!(table.set_part_property(
            111,
            PROP_TRANSITION_STATE_TO_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(104))
        ));
        assert!(table.set_part_property(
            111,
            PROP_TRANSITION_FLAGS,
            BorrowedValue::Unsigned(
                TRANSITION_FLAG_ENABLE_EXIT_TIME | TRANSITION_FLAG_EXIT_TIME_IS_PERCENTAGE
            )
        ));
        assert!(table.set_part_property(
            111,
            PROP_TRANSITION_EXIT_TIME,
            BorrowedValue::Unsigned(100)
        ));
        // playing -> restoring at exit_time 100%
        assert!(table.create_part(112, MotionPart::Transition, Some(104)));
        assert!(table.set_part_property(
            112,
            PROP_TRANSITION_STATE_TO_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(105))
        ));
        assert!(table.set_part_property(
            112,
            PROP_TRANSITION_FLAGS,
            BorrowedValue::Unsigned(
                TRANSITION_FLAG_ENABLE_EXIT_TIME | TRANSITION_FLAG_EXIT_TIME_IS_PERCENTAGE
            )
        ));
        assert!(table.set_part_property(
            112,
            PROP_TRANSITION_EXIT_TIME,
            BorrowedValue::Unsigned(100)
        ));
        // restoring -> done at exit_time 100%
        assert!(table.create_part(113, MotionPart::Transition, Some(105)));
        assert!(table.set_part_property(
            113,
            PROP_TRANSITION_STATE_TO_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(106))
        ));
        assert!(table.set_part_property(
            113,
            PROP_TRANSITION_FLAGS,
            BorrowedValue::Unsigned(
                TRANSITION_FLAG_ENABLE_EXIT_TIME | TRANSITION_FLAG_EXIT_TIME_IS_PERCENTAGE
            )
        ));
        assert!(table.set_part_property(
            113,
            PROP_TRANSITION_EXIT_TIME,
            BorrowedValue::Unsigned(100)
        ));

        assert!(table.play(500, 100, vec![Some(NodeIdx::ROOT)], None));
        let mut writes = Vec::new();
        let mut exits = Vec::new();

        // First step enters `waiting` (step_dt = 0 on SM first step).
        let _ = table.advance(
            0.0,
            &tree,
            &mut haptics,
            |_, _| None,
            &mut writes,
            &mut exits,
        );
        assert!(haptics.take_pending().is_empty());

        // Step 16ms: waiting finishes at 10ms, enters playing with leftover 6ms -> 0ms @ 10.0, 4ms @ 14.0!
        haptics.advance_clock(0.016);
        let _ = table.advance(
            0.016,
            &tree,
            &mut haptics,
            |_, _| None,
            &mut writes,
            &mut exits,
        );
        let cmds = haptics.take_pending();
        assert_eq!(cmds.len(), 1);
        match &cmds[0].kind {
            EngineHapticCommandKind::Pulses { pulses, .. } => {
                assert_eq!(pulses.len(), 2);
                assert!((pulses[0].eval_offset_ms - 10.0).abs() < 1e-2);
                assert!((pulses[1].eval_offset_ms - 14.0).abs() < 1e-2);
            }
            other => panic!("expected Pulses, got {other:?}"),
        }

        // Step 120ms: playing finishes naturally (playing -> restoring -> done), preserving terminal 100ms pulse (ZERO Stop!).
        haptics.advance_clock(0.120);
        let _ = table.advance(
            0.120,
            &tree,
            &mut haptics,
            |_, _| None,
            &mut writes,
            &mut exits,
        );
        let finish_cmds = haptics.take_pending();
        assert!(
            !finish_cmds
                .iter()
                .any(|c| matches!(c.kind, EngineHapticCommandKind::Stop { .. })),
            "natural completion must NOT stop terminal pulse: {finish_cmds:?}"
        );
        assert_eq!(finish_cmds.len(), 1);
        match &finish_cmds[0].kind {
            EngineHapticCommandKind::Pulses { pulses, .. } => {
                assert_eq!(pulses.len(), 1);
                assert_eq!(pulses[0].duration_ms, 200);
                // Remaining time in playing was 94ms -> eval_offset_ms == 94.0.
                assert!((pulses[0].eval_offset_ms - 94.0).abs() < 1e-1);
            }
            other => panic!("expected terminal Pulses, got {other:?}"),
        }
    }

    #[test]
    fn haptic_sm_reverse_natural_completion_vs_early_exit_time_50_percent() {
        use crate::haptic::EngineHapticCommandKind;
        let mut table = MotionTable::new();
        let tree = TreeTable::new(1);
        let mut haptics = HapticQueue::new();

        // Reverse state (speed = -1.0): 100ms -> 0ms, pulses at 100ms (entry) and 0ms (terminal).
        let rev_anim = add_haptic_anim(
            &mut table,
            1,
            1000,
            100,
            0,
            -1.0,
            0,
            &[(0, 150, 0.9), (100, 20, 0.5)],
        );
        let done_anim = add_haptic_anim(&mut table, 20, 1000, 1, 0, 1.0, 0, &[]);

        assert!(table.create_part(100, MotionPart::StateMachine, None));
        assert!(table.create_part(101, MotionPart::SmLayer, Some(100)));
        assert!(table.create_part(102, MotionPart::EntryState, Some(101)));
        assert!(table.create_part(103, MotionPart::AnimState, Some(101)));
        assert!(table.set_part_property(
            103,
            PROP_ANIM_STATE_ANIMATION_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(rev_anim))
        ));
        assert!(table.create_part(104, MotionPart::AnimState, Some(101)));
        assert!(table.set_part_property(
            104,
            PROP_ANIM_STATE_ANIMATION_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(done_anim))
        ));
        assert!(table.create_part(110, MotionPart::Transition, Some(102)));
        assert!(table.set_part_property(
            110,
            PROP_TRANSITION_STATE_TO_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(103))
        ));
        assert!(table.create_part(111, MotionPart::Transition, Some(103)));
        assert!(table.set_part_property(
            111,
            PROP_TRANSITION_STATE_TO_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(104))
        ));
        assert!(table.set_part_property(
            111,
            PROP_TRANSITION_FLAGS,
            BorrowedValue::Unsigned(
                TRANSITION_FLAG_ENABLE_EXIT_TIME | TRANSITION_FLAG_EXIT_TIME_IS_PERCENTAGE
            )
        ));
        assert!(table.set_part_property(
            111,
            PROP_TRANSITION_EXIT_TIME,
            BorrowedValue::Unsigned(100)
        ));

        assert!(table.play(500, 100, vec![Some(NodeIdx::ROOT)], None));
        let mut writes = Vec::new();
        let mut exits = Vec::new();

        // Entry fires 100ms pulse ONCE.
        let _ = table.advance(
            0.0,
            &tree,
            &mut haptics,
            |_, _| None,
            &mut writes,
            &mut exits,
        );
        let entry_cmds = haptics.take_pending();
        assert_eq!(entry_cmds.len(), 1);
        match &entry_cmds[0].kind {
            EngineHapticCommandKind::Pulses { pulses, .. } => {
                assert_eq!(pulses.len(), 1);
                assert_eq!(pulses[0].duration_ms, 20);
            }
            other => panic!("expected reverse entry pulse, got {other:?}"),
        }

        // Mid step (40ms): does NOT re-fire 100ms pulse.
        haptics.advance_clock(0.040);
        let _ = table.advance(
            0.040,
            &tree,
            &mut haptics,
            |_, _| None,
            &mut writes,
            &mut exits,
        );
        assert!(haptics.take_pending().is_empty());

        // Complete reverse play (80ms): fires terminal 0ms pulse and preserves it (NO Stop!).
        haptics.advance_clock(0.080);
        let _ = table.advance(
            0.080,
            &tree,
            &mut haptics,
            |_, _| None,
            &mut writes,
            &mut exits,
        );
        let end_cmds = haptics.take_pending();
        assert!(
            !end_cmds
                .iter()
                .any(|c| matches!(c.kind, EngineHapticCommandKind::Stop { .. })),
            "reverse natural completion must preserve terminal pulse: {end_cmds:?}"
        );
        assert_eq!(end_cmds.len(), 1);
        match &end_cmds[0].kind {
            EngineHapticCommandKind::Pulses { pulses, .. } => {
                assert_eq!(pulses.len(), 1);
                assert_eq!(pulses[0].duration_ms, 150);
                assert!((pulses[0].eval_offset_ms - 60.0).abs() < 1e-1);
            }
            other => panic!("expected terminal reverse pulse, got {other:?}"),
        }

        // Now test authored early exit-time=50% -> MUST emit Stop!
        let early_anim = add_haptic_anim(&mut table, 200, 1000, 100, 0, 1.0, 0, &[(10, 500, 0.8)]);
        assert!(table.create_part(300, MotionPart::StateMachine, None));
        assert!(table.create_part(301, MotionPart::SmLayer, Some(300)));
        assert!(table.create_part(302, MotionPart::EntryState, Some(301)));
        assert!(table.create_part(303, MotionPart::AnimState, Some(301)));
        assert!(table.set_part_property(
            303,
            PROP_ANIM_STATE_ANIMATION_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(early_anim))
        ));
        assert!(table.create_part(304, MotionPart::AnimState, Some(301)));
        assert!(table.set_part_property(
            304,
            PROP_ANIM_STATE_ANIMATION_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(done_anim))
        ));
        assert!(table.create_part(310, MotionPart::Transition, Some(302)));
        assert!(table.set_part_property(
            310,
            PROP_TRANSITION_STATE_TO_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(303))
        ));
        assert!(table.create_part(311, MotionPart::Transition, Some(303)));
        assert!(table.set_part_property(
            311,
            PROP_TRANSITION_STATE_TO_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(304))
        ));
        assert!(table.set_part_property(
            311,
            PROP_TRANSITION_FLAGS,
            BorrowedValue::Unsigned(
                TRANSITION_FLAG_ENABLE_EXIT_TIME | TRANSITION_FLAG_EXIT_TIME_IS_PERCENTAGE
            )
        ));
        assert!(table.set_part_property(
            311,
            PROP_TRANSITION_EXIT_TIME,
            BorrowedValue::Unsigned(50)
        ));

        assert!(table.play(501, 300, vec![Some(NodeIdx::ROOT)], None));
        let _ = table.advance(
            0.0,
            &tree,
            &mut haptics,
            |_, _| None,
            &mut writes,
            &mut exits,
        );
        let _ = haptics.take_pending();
        haptics.advance_clock(0.020);
        let _ = table.advance(
            0.020,
            &tree,
            &mut haptics,
            |_, _| None,
            &mut writes,
            &mut exits,
        );
        let play_cmds = haptics.take_pending();
        let owner = match play_cmds[0].kind {
            EngineHapticCommandKind::Pulses { owner_id, .. } => owner_id,
            ref other => panic!("expected Pulses, got {other:?}"),
        };
        // Cross 50% early exit-time -> must cancel `owner` immediately!
        haptics.advance_clock(0.040);
        let _ = table.advance(
            0.040,
            &tree,
            &mut haptics,
            |_, _| None,
            &mut writes,
            &mut exits,
        );
        let stop_cmds = haptics.take_pending();
        assert!(
            stop_cmds
                .iter()
                .any(|c| matches!(c.kind, EngineHapticCommandKind::Stop { owner_id } if owner_id == owner)),
            "authored mid-play exit-time=50% must emit Stop for owner {owner}: {stop_cmds:?}"
        );
    }

    #[test]
    fn haptic_sm_layer_a_interruption_isolates_layer_b_and_cycling_auto_expires() {
        use crate::haptic::EngineHapticCommandKind;
        let mut table = MotionTable::new();
        let tree = TreeTable::new(1);
        let mut haptics = HapticQueue::new();

        let anim_a1 = add_haptic_anim(&mut table, 1, 1000, 100, 0, 1.0, 0, &[(0, 500, 0.8)]);
        let anim_a2 = add_haptic_anim(&mut table, 20, 1000, 100, 0, 1.0, 0, &[]);
        let anim_b = add_haptic_anim(&mut table, 40, 1000, 50, 1, 1.0, 0, &[(0, 10, 0.6)]);

        assert!(table.create_part(100, MotionPart::StateMachine, None));
        assert!(table.create_part(101, MotionPart::SmTrigger, Some(100)));
        assert!(table.set_part_property(101, PROP_SM_COMPONENT_NAME, BorrowedValue::Text("cut")));

        // Layer 0 (A)
        assert!(table.create_part(110, MotionPart::SmLayer, Some(100)));
        assert!(table.create_part(111, MotionPart::EntryState, Some(110)));
        assert!(table.create_part(112, MotionPart::AnimState, Some(110)));
        assert!(table.set_part_property(
            112,
            PROP_ANIM_STATE_ANIMATION_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(anim_a1))
        ));
        assert!(table.create_part(113, MotionPart::AnimState, Some(110)));
        assert!(table.set_part_property(
            113,
            PROP_ANIM_STATE_ANIMATION_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(anim_a2))
        ));
        assert!(table.create_part(114, MotionPart::Transition, Some(111)));
        assert!(table.set_part_property(
            114,
            PROP_TRANSITION_STATE_TO_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(112))
        ));
        assert!(table.create_part(115, MotionPart::Transition, Some(112)));
        assert!(table.set_part_property(
            115,
            PROP_TRANSITION_STATE_TO_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(113))
        ));
        assert!(table.create_part(116, MotionPart::CondTrigger, Some(115)));
        assert!(table.set_part_property(
            116,
            PROP_CONDITION_INPUT_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(101))
        ));

        // Layer 1 (B): looping 50ms animation with 10ms pulse.
        assert!(table.create_part(120, MotionPart::SmLayer, Some(100)));
        assert!(table.create_part(121, MotionPart::EntryState, Some(120)));
        assert!(table.create_part(122, MotionPart::AnimState, Some(120)));
        assert!(table.set_part_property(
            122,
            PROP_ANIM_STATE_ANIMATION_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(anim_b))
        ));
        assert!(table.create_part(123, MotionPart::Transition, Some(121)));
        assert!(table.set_part_property(
            123,
            PROP_TRANSITION_STATE_TO_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(122))
        ));

        assert!(table.play(600, 100, vec![Some(NodeIdx::ROOT)], None));
        let mut writes = Vec::new();
        let mut exits = Vec::new();
        let _ = table.advance(
            0.0,
            &tree,
            &mut haptics,
            |_, _| None,
            &mut writes,
            &mut exits,
        );
        let init_cmds = haptics.take_pending();
        assert_eq!(init_cmds.len(), 2, "both layers emit distinct owners");
        let owner_a = match init_cmds[0].kind {
            EngineHapticCommandKind::Pulses { owner_id, .. } => owner_id,
            ref other => panic!("expected Pulses A, got {other:?}"),
        };
        let owner_b = match init_cmds[1].kind {
            EngineHapticCommandKind::Pulses { owner_id, .. } => owner_id,
            ref other => panic!("expected Pulses B, got {other:?}"),
        };
        assert_ne!(owner_a, owner_b);

        // Interrupt layer A via trigger: stops owner_a ONLY, never owner_b.
        assert!(table.fire_trigger(600, 101));
        haptics.advance_clock(0.005);
        let _ = table.advance(
            0.005,
            &tree,
            &mut haptics,
            |_, _| None,
            &mut writes,
            &mut exits,
        );
        let cut_cmds = haptics.take_pending();
        assert!(cut_cmds.iter().any(
            |c| matches!(c.kind, EngineHapticCommandKind::Stop { owner_id } if owner_id == owner_a)
        ));
        assert!(!cut_cmds.iter().any(
            |c| matches!(c.kind, EngineHapticCommandKind::Stop { owner_id } if owner_id == owner_b)
        ));

        // Run 120 cycles on always-visible looping layer B -> bounded active owners (<= 1).
        for _ in 0..120 {
            haptics.advance_clock(0.050);
            let _ = table.advance(
                0.050,
                &tree,
                &mut haptics,
                |_, _| None,
                &mut writes,
                &mut exits,
            );
            let _ = haptics.take_pending();
            assert!(
                haptics.active_owner_count() <= 1,
                "active owners must stay bounded on cycling animator"
            );
        }
        assert!(table.playing[0].trailing_haptic_owners.is_empty());
    }

    #[test]
    fn haptic_loop_zero_double_fire_at_60fps_10ms_and_exact_reverse() {
        use crate::haptic::EngineHapticCommandKind;
        let tree = TreeTable::new(1);
        let mut writes = Vec::new();
        let mut exits = Vec::new();

        // 1. 1000ms forward Loop at 60fps for 125 frames (2 full cycles) -> fires 0ms exactly 3 times (t=0, 1s, 2s).
        let mut table = MotionTable::new();
        let mut haptics = HapticQueue::new();
        let anim_60 = add_haptic_anim(&mut table, 1, 1000, 1000, 1, 1.0, 0, &[(0, 5, 0.8)]);
        assert!(table.play(100, anim_60, vec![Some(NodeIdx::ROOT)], None));
        let mut count_60 = 0usize;
        let dt = 1.0 / 60.0;
        for _ in 0..125 {
            haptics.advance_clock(dt);
            let _ = table.advance(
                dt,
                &tree,
                &mut haptics,
                |_, _| None,
                &mut writes,
                &mut exits,
            );
            for cmd in haptics.take_pending() {
                if let EngineHapticCommandKind::Pulses { pulses, .. } = cmd.kind {
                    count_60 += pulses.len();
                }
            }
        }
        assert_eq!(
            count_60, 3,
            "1000ms @ 60fps over 2.08s must fire 0ms pulse exactly 3 times"
        );

        // 2. 100ms forward Loop at 10ms steps for 25 steps -> fires 0ms exactly 3 times (0, 100, 200ms).
        let mut table2 = MotionTable::new();
        let mut haptics2 = HapticQueue::new();
        let anim_10 = add_haptic_anim(&mut table2, 1, 1000, 100, 1, 1.0, 0, &[(0, 5, 0.8)]);
        assert!(table2.play(101, anim_10, vec![Some(NodeIdx::ROOT)], None));
        let mut count_10 = 0usize;
        for _ in 0..25 {
            haptics2.advance_clock(0.010);
            let _ = table2.advance(
                0.010,
                &tree,
                &mut haptics2,
                |_, _| None,
                &mut writes,
                &mut exits,
            );
            for cmd in haptics2.take_pending() {
                if let EngineHapticCommandKind::Pulses { pulses, .. } = cmd.kind {
                    count_10 += pulses.len();
                }
            }
        }
        assert_eq!(
            count_10, 3,
            "100ms @ 10ms over 250ms must fire 0ms pulse exactly 3 times"
        );

        // 3. 100ms reverse Loop (speed=-1) hitting exact wrap (dt=0.100) then 16ms -> no double-fire of 100ms!
        let mut table3 = MotionTable::new();
        let mut haptics3 = HapticQueue::new();
        let anim_rev = add_haptic_anim(&mut table3, 1, 1000, 100, 1, -1.0, 0, &[(100, 5, 0.8)]);
        assert!(table3.play(102, anim_rev, vec![Some(NodeIdx::ROOT)], None));
        let _ = table3.advance(
            0.0,
            &tree,
            &mut haptics3,
            |_, _| None,
            &mut writes,
            &mut exits,
        );
        assert_eq!(haptics3.take_pending().len(), 1); // initial entry at 100ms
        haptics3.advance_clock(0.100);
        let _ = table3.advance(
            0.100,
            &tree,
            &mut haptics3,
            |_, _| None,
            &mut writes,
            &mut exits,
        );
        assert_eq!(haptics3.take_pending().len(), 1); // exact wrap fires 100ms once
        haptics3.advance_clock(0.016);
        let _ = table3.advance(
            0.016,
            &tree,
            &mut haptics3,
            |_, _| None,
            &mut writes,
            &mut exits,
        );
        assert!(
            haptics3.take_pending().is_empty(),
            "step immediately after exact reverse wrap must NOT double-fire end pulse"
        );

        // 4. 100ms reverse Loop at 60fps over 250ms (15 frames) -> fires 100ms pulse 3 times (0ms, 100ms, 200ms).
        let mut table4 = MotionTable::new();
        let mut haptics4 = HapticQueue::new();
        let anim_rev60 = add_haptic_anim(&mut table4, 1, 1000, 100, 1, -1.0, 0, &[(100, 5, 0.8)]);
        assert!(table4.play(103, anim_rev60, vec![Some(NodeIdx::ROOT)], None));
        let mut count_rev60 = 0usize;
        for _ in 0..15 {
            haptics4.advance_clock(dt);
            let _ = table4.advance(
                dt,
                &tree,
                &mut haptics4,
                |_, _| None,
                &mut writes,
                &mut exits,
            );
            for cmd in haptics4.take_pending() {
                if let EngineHapticCommandKind::Pulses { pulses, .. } = cmd.kind {
                    count_rev60 += pulses.len();
                }
            }
        }
        assert_eq!(
            count_rev60, 3,
            "100ms reverse Loop @ 60fps over 250ms must fire end pulse 3 times"
        );

        // 5. Multi-wrap 100ms forward Loop at dt=0.25s + 0.25s + 0.001s (speed=1.0 & speed=2.0) -> exact wrap counts with zero dropped or double-fired 0ms pulses!
        for (speed, expected_total) in [(1.0f32, 6usize), (2.0f32, 11usize)] {
            let mut tm = MotionTable::new();
            let mut hm = HapticQueue::new();
            let am = add_haptic_anim(&mut tm, 1, 1000, 100, 1, speed, 0, &[(0, 2, 0.8)]);
            assert!(tm.play(104, am, vec![Some(NodeIdx::ROOT)], None));
            let mut hits = 0usize;
            for step in [0.25f32, 0.25f32, 0.001f32] {
                hm.advance_clock(step);
                let _ = tm.advance(step, &tree, &mut hm, |_, _| None, &mut writes, &mut exits);
                for cmd in hm.take_pending() {
                    if let EngineHapticCommandKind::Pulses { pulses, .. } = cmd.kind {
                        hits += pulses.len();
                    }
                }
            }
            assert_eq!(
                hits, expected_total,
                "multi-wrap 100ms loop speed={speed} over 0.501s must fire exactly {expected_total} times"
            );
        }
    }

    #[test]
    fn haptic_sm_loop_exit_time_caps_sweep_and_mid_cycle_150_stops() {
        use crate::haptic::EngineHapticCommandKind;
        let mut table = MotionTable::new();
        let tree = TreeTable::new(1);
        let mut haptics = HapticQueue::new();
        let mut writes = Vec::new();
        let mut exits = Vec::new();

        // State A: 100ms Loop with pulses at 0ms and 5ms, exiting to B at exit-time=100%.
        let loop_anim = add_haptic_anim(
            &mut table,
            1,
            1000,
            100,
            1, // Loop
            1.0,
            0,
            &[(0, 3, 0.7), (5, 3, 0.7)],
        );
        let done_anim = add_haptic_anim(&mut table, 20, 1000, 10, 0, 1.0, 0, &[]);

        assert!(table.create_part(100, MotionPart::StateMachine, None));
        assert!(table.create_part(101, MotionPart::SmLayer, Some(100)));
        assert!(table.create_part(102, MotionPart::EntryState, Some(101)));
        assert!(table.create_part(103, MotionPart::AnimState, Some(101)));
        assert!(table.set_part_property(
            103,
            PROP_ANIM_STATE_ANIMATION_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(loop_anim))
        ));
        assert!(table.create_part(104, MotionPart::AnimState, Some(101)));
        assert!(table.set_part_property(
            104,
            PROP_ANIM_STATE_ANIMATION_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(done_anim))
        ));
        assert!(table.create_part(110, MotionPart::Transition, Some(102)));
        assert!(table.set_part_property(
            110,
            PROP_TRANSITION_STATE_TO_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(103))
        ));
        assert!(table.create_part(111, MotionPart::Transition, Some(103)));
        assert!(table.set_part_property(
            111,
            PROP_TRANSITION_STATE_TO_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(104))
        ));
        assert!(table.set_part_property(
            111,
            PROP_TRANSITION_FLAGS,
            BorrowedValue::Unsigned(
                TRANSITION_FLAG_ENABLE_EXIT_TIME | TRANSITION_FLAG_EXIT_TIME_IS_PERCENTAGE
            )
        ));
        assert!(table.set_part_property(
            111,
            PROP_TRANSITION_EXIT_TIME,
            BorrowedValue::Unsigned(100)
        ));

        assert!(table.play(500, 100, vec![Some(NodeIdx::ROOT)], None));
        let _ = table.advance(
            0.0,
            &tree,
            &mut haptics,
            |_, _| None,
            &mut writes,
            &mut exits,
        );
        let _ = haptics.take_pending();
        haptics.advance_clock(0.090);
        let _ = table.advance(
            0.090,
            &tree,
            &mut haptics,
            |_, _| None,
            &mut writes,
            &mut exits,
        );
        let _ = haptics.take_pending();
        // Step 20ms across exit-time=100%: MUST NOT leak cycle-2 0ms or 5ms phantom pulses!
        haptics.advance_clock(0.020);
        let _ = table.advance(
            0.020,
            &tree,
            &mut haptics,
            |_, _| None,
            &mut writes,
            &mut exits,
        );
        let exit_cmds = haptics.take_pending();
        assert!(
            exit_cmds.is_empty(),
            "loop exiting at exit-time=100% must not leak post-exit cycle-2 pulses: {exit_cmds:?}"
        );

        // State with exit-time=150% on a Loop MUST treat mid-cycle exit as interruption (emit Stop).
        let loop_anim2 = add_haptic_anim(&mut table, 200, 1000, 100, 1, 1.0, 0, &[(10, 500, 0.8)]);
        assert!(table.create_part(300, MotionPart::StateMachine, None));
        assert!(table.create_part(301, MotionPart::SmLayer, Some(300)));
        assert!(table.create_part(302, MotionPart::EntryState, Some(301)));
        assert!(table.create_part(303, MotionPart::AnimState, Some(301)));
        assert!(table.set_part_property(
            303,
            PROP_ANIM_STATE_ANIMATION_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(loop_anim2))
        ));
        assert!(table.create_part(304, MotionPart::AnimState, Some(301)));
        assert!(table.set_part_property(
            304,
            PROP_ANIM_STATE_ANIMATION_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(done_anim))
        ));
        assert!(table.create_part(310, MotionPart::Transition, Some(302)));
        assert!(table.set_part_property(
            310,
            PROP_TRANSITION_STATE_TO_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(303))
        ));
        assert!(table.create_part(311, MotionPart::Transition, Some(303)));
        assert!(table.set_part_property(
            311,
            PROP_TRANSITION_STATE_TO_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(304))
        ));
        assert!(table.set_part_property(
            311,
            PROP_TRANSITION_FLAGS,
            BorrowedValue::Unsigned(
                TRANSITION_FLAG_ENABLE_EXIT_TIME | TRANSITION_FLAG_EXIT_TIME_IS_PERCENTAGE
            )
        ));
        assert!(table.set_part_property(
            311,
            PROP_TRANSITION_EXIT_TIME,
            BorrowedValue::Unsigned(150)
        ));
        assert!(table.play(501, 300, vec![Some(NodeIdx::ROOT)], None));
        let _ = table.advance(
            0.0,
            &tree,
            &mut haptics,
            |_, _| None,
            &mut writes,
            &mut exits,
        );
        let _ = haptics.take_pending();
        haptics.advance_clock(0.020);
        let _ = table.advance(
            0.020,
            &tree,
            &mut haptics,
            |_, _| None,
            &mut writes,
            &mut exits,
        );
        let owner = match haptics.take_pending()[0].kind {
            EngineHapticCommandKind::Pulses { owner_id, .. } => owner_id,
            ref other => panic!("expected Pulses, got {other:?}"),
        };
        // Advance 140ms to reach 150ms (150% mid-cycle exit) -> must Stop `owner`!
        haptics.advance_clock(0.140);
        let _ = table.advance(
            0.140,
            &tree,
            &mut haptics,
            |_, _| None,
            &mut writes,
            &mut exits,
        );
        let mid_cmds = haptics.take_pending();
        assert!(
            mid_cmds
                .iter()
                .any(|c| matches!(c.kind, EngineHapticCommandKind::Stop { owner_id } if owner_id == owner)),
            "mid-cycle exit-time=150% on Loop must emit Stop: {mid_cmds:?}"
        );

        // Multi-cycle exit-time=200% at speed=0.3 must NOT leak a cycle-3 0ms pulse.
        let loop_anim3 = add_haptic_anim(&mut table, 400, 1000, 1000, 1, 0.3, 0, &[(0, 5, 0.7)]);
        assert!(table.create_part(500, MotionPart::StateMachine, None));
        assert!(table.create_part(501, MotionPart::SmLayer, Some(500)));
        assert!(table.create_part(502, MotionPart::EntryState, Some(501)));
        assert!(table.create_part(503, MotionPart::AnimState, Some(501)));
        assert!(table.set_part_property(
            503,
            PROP_ANIM_STATE_ANIMATION_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(loop_anim3))
        ));
        assert!(table.create_part(504, MotionPart::AnimState, Some(501)));
        assert!(table.set_part_property(
            504,
            PROP_ANIM_STATE_ANIMATION_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(done_anim))
        ));
        assert!(table.create_part(510, MotionPart::Transition, Some(502)));
        assert!(table.set_part_property(
            510,
            PROP_TRANSITION_STATE_TO_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(503))
        ));
        assert!(table.create_part(511, MotionPart::Transition, Some(503)));
        assert!(table.set_part_property(
            511,
            PROP_TRANSITION_STATE_TO_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(504))
        ));
        assert!(table.set_part_property(
            511,
            PROP_TRANSITION_FLAGS,
            BorrowedValue::Unsigned(
                TRANSITION_FLAG_ENABLE_EXIT_TIME | TRANSITION_FLAG_EXIT_TIME_IS_PERCENTAGE
            )
        ));
        assert!(table.set_part_property(
            511,
            PROP_TRANSITION_EXIT_TIME,
            BorrowedValue::Unsigned(200)
        ));
        assert!(table.play(502, 500, vec![Some(NodeIdx::ROOT)], None));
        let _ = table.advance(
            0.0,
            &tree,
            &mut haptics,
            |_, _| None,
            &mut writes,
            &mut exits,
        );
        let c0 = haptics.take_pending();
        assert_eq!(c0.len(), 1); // cycle 1 start
        // Jump from 0.0 -> 0.5s timeline (dt = 0.5 / 0.3), then coarse step across exit-time=200% (2.0s timeline).
        haptics.advance_clock(0.5 / 0.3);
        let _ = table.advance(
            0.5 / 0.3,
            &tree,
            &mut haptics,
            |_, _| None,
            &mut writes,
            &mut exits,
        );
        assert!(haptics.take_pending().is_empty());
        // Coarse step of 6.0s (advances timeline 1.8s -> reaches 2.3s > 2.0s exit): must fire ONLY cycle 2's 0ms (1 pulse), NOT cycle 3!
        haptics.advance_clock(6.0);
        let _ = table.advance(
            6.0,
            &tree,
            &mut haptics,
            |_, _| None,
            &mut writes,
            &mut exits,
        );
        let c_exit = haptics.take_pending();
        let total_pulses: usize = c_exit
            .iter()
            .map(|c| match &c.kind {
                EngineHapticCommandKind::Pulses { pulses, .. } => pulses.len(),
                _ => 0,
            })
            .sum();
        assert_eq!(
            total_pulses, 1,
            "exit-time=200% at speed=0.3 must emit only cycle 2's 0ms pulse and zero cycle-3 pulse: {c_exit:?}"
        );
    }

    #[test]
    fn haptic_retired_node_clears_motion_targets_preventing_recycled_slot_leak() {
        let mut table = MotionTable::new();
        let mut tree = TreeTable::new(1);
        let mut haptics = HapticQueue::new();
        let mut writes = Vec::new();
        let mut exits = Vec::new();

        let box_id = tree.create_node(
            NodeIdx::ROOT,
            None,
            crate::tree::NodeKind::Box,
            409,
            10,
            crate::id::StackingCtxId::ROOT,
        );
        let box_idx = box_id.idx;
        let anim_id = add_haptic_anim(&mut table, 1, 1000, 100, 0, 1.0, 0, &[(50, 20, 0.8)]);
        assert!(table.play(100, anim_id, vec![Some(box_idx)], None));
        let _ = table.advance(
            0.0,
            &tree,
            &mut haptics,
            |_, _| None,
            &mut writes,
            &mut exits,
        );
        assert!(haptics.take_pending().is_empty());

        // Retire box_idx and immediately recycle that NodeIdx for an unrelated new box.
        let mut retired = Vec::new();
        tree.drop_subtree(box_idx, &mut retired);
        table.stop_haptics_for_retired_node(box_idx, &mut haptics);
        let recycled_id = tree.create_node(
            NodeIdx::ROOT,
            None,
            crate::tree::NodeKind::Box,
            409,
            11,
            crate::id::StackingCtxId::ROOT,
        );
        assert_eq!(recycled_id.idx, box_idx);

        // Advancing past 50ms must NOT emit a pulse under the unrelated recycled box!
        haptics.advance_clock(0.060);
        let _ = table.advance(
            0.060,
            &tree,
            &mut haptics,
            |_, _| None,
            &mut writes,
            &mut exits,
        );
        assert!(
            haptics.take_pending().is_empty(),
            "retired node's motion must not bind to recycled NodeIdx slot"
        );
    }

    #[test]
    fn haptic_sm_leaving_held_state_emits_entered_state_zero_ms_pulse() {
        use crate::haptic::EngineHapticCommandKind;
        let mut table = MotionTable::new();
        let tree = TreeTable::new(1);
        let mut haptics = HapticQueue::new();
        let mut writes = Vec::new();
        let mut exits = Vec::new();

        let anim_a = add_haptic_anim(&mut table, 1, 1000, 100, 0, 1.0, 0, &[(0, 500, 0.6)]);
        let anim_b = add_haptic_anim(&mut table, 20, 1000, 100, 0, 1.0, 0, &[(0, 25, 0.9)]);

        assert!(table.create_part(100, MotionPart::StateMachine, None));
        assert!(table.create_part(101, MotionPart::SmBool, Some(100)));
        assert!(table.set_part_property(101, PROP_SM_COMPONENT_NAME, BorrowedValue::Text("hold")));
        assert!(table.set_part_property(101, PROP_SM_BOOL_VALUE, BorrowedValue::Bool(true)));
        assert!(table.create_part(102, MotionPart::SmTrigger, Some(100)));
        assert!(table.set_part_property(102, PROP_SM_COMPONENT_NAME, BorrowedValue::Text("go")));

        assert!(table.create_part(110, MotionPart::SmLayer, Some(100)));
        assert!(table.create_part(111, MotionPart::EntryState, Some(110)));
        assert!(table.create_part(112, MotionPart::AnimState, Some(110)));
        assert!(table.set_part_property(
            112,
            PROP_ANIM_STATE_ANIMATION_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(anim_a))
        ));
        assert!(table.create_part(113, MotionPart::AnimState, Some(110)));
        assert!(table.set_part_property(
            113,
            PROP_ANIM_STATE_ANIMATION_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(anim_b))
        ));
        // Entry -> A
        assert!(table.create_part(114, MotionPart::Transition, Some(111)));
        assert!(table.set_part_property(
            114,
            PROP_TRANSITION_STATE_TO_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(112))
        ));
        // Self-hold on A while `hold == true`
        assert!(table.create_part(115, MotionPart::Transition, Some(112)));
        assert!(table.set_part_property(
            115,
            PROP_TRANSITION_STATE_TO_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(112))
        ));
        assert!(table.set_part_property(115, PROP_TRANSITION_IS_HOLD, BorrowedValue::Bool(true)));
        assert!(table.create_part(116, MotionPart::CondBool, Some(115)));
        assert!(table.set_part_property(
            116,
            PROP_CONDITION_INPUT_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(101))
        ));
        // A -> B on trigger `go`
        assert!(table.create_part(117, MotionPart::Transition, Some(112)));
        assert!(table.set_part_property(
            117,
            PROP_TRANSITION_STATE_TO_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(113))
        ));
        assert!(table.create_part(118, MotionPart::CondTrigger, Some(117)));
        assert!(table.set_part_property(
            118,
            PROP_CONDITION_INPUT_ID,
            BorrowedValue::Id(crate::id::ObjectRef::Id(102))
        ));

        assert!(table.play(500, 100, vec![Some(NodeIdx::ROOT)], None));
        let _ = table.advance(
            0.0,
            &tree,
            &mut haptics,
            |_, _| None,
            &mut writes,
            &mut exits,
        );
        let _ = haptics.take_pending();

        // Fire `go` while A is held -> transitions to unheld B and MUST emit B's 0ms pulse!
        assert!(table.fire_trigger(500, 102));
        haptics.advance_clock(0.016);
        let _ = table.advance(
            0.016,
            &tree,
            &mut haptics,
            |_, _| None,
            &mut writes,
            &mut exits,
        );
        let cmds = haptics.take_pending();
        assert!(
            cmds.iter().any(|c| matches!(
                &c.kind,
                EngineHapticCommandKind::Pulses { pulses, .. }
                    if pulses.len() == 1 && pulses[0].duration_ms == 25
            )),
            "leaving held state A into unheld state B must emit B's 0ms pulse: {cmds:?}"
        );
    }

    #[test]
    fn haptic_grouped_exit_per_owner_visibility_isolates_hidden_child() {
        use crate::haptic::EngineHapticCommandKind;
        use crate::tree::{NodeFlags, NodeKind};

        let mut table = MotionTable::new();
        let mut tree = TreeTable::new(1);
        let mut haptics = HapticQueue::new();
        let mut writes = Vec::new();
        let mut exits = Vec::new();

        let parent_id = tree.create_node(
            NodeIdx::ROOT,
            None,
            NodeKind::Box,
            409,
            10,
            crate::id::StackingCtxId::ROOT,
        );
        let child_id = tree.create_node(
            parent_id.idx,
            None,
            NodeKind::Box,
            409,
            11,
            crate::id::StackingCtxId::ROOT,
        );
        let parent_idx = parent_id.idx;
        let child_idx = child_id.idx;

        // Build one grouped exit animation with 2 haptic owners:
        // slot 0 (parent_idx): pulses at 0ms (500ms dur, 0.6) and 50ms (20ms dur, 0.7)
        // slot 1 (child_idx): pulses at 0ms (500ms dur, 0.8) and 50ms (25ms dur, 0.9)
        assert!(table.create_part(1, MotionPart::Animation, None));
        assert!(table.set_part_property(1, PROP_ANIM_FPS, BorrowedValue::Unsigned(1000)));
        assert!(table.set_part_property(1, PROP_ANIM_DURATION, BorrowedValue::Unsigned(100)));
        assert!(table.set_part_property(1, PROP_ANIM_LOOP, BorrowedValue::Unsigned(0)));
        // Slot 0
        assert!(table.create_part(2, MotionPart::KeyedObject, Some(1)));
        assert!(table.set_part_property(2, PROP_KEYED_OBJECT_ID, BorrowedValue::Unsigned(0)));
        assert!(table.create_part(3, MotionPart::KeyedProperty, Some(2)));
        assert!(table.set_part_property(3, PROP_KEYED_PROPERTY_KEY, BorrowedValue::Unsigned(0)));
        assert!(table.create_part(4, MotionPart::KeyFrameHaptic, Some(3)));
        assert!(table.set_part_property(4, PROP_KEYFRAME_FRAME, BorrowedValue::Unsigned(0)));
        assert!(table.set_part_property(4, PROP_KEYFRAME_HAPTIC_DURATION_MS, BorrowedValue::Unsigned(500)));
        assert!(table.set_part_property(4, PROP_KEYFRAME_HAPTIC_INTENSITY, BorrowedValue::Number(0.6)));
        assert!(table.create_part(5, MotionPart::KeyFrameHaptic, Some(3)));
        assert!(table.set_part_property(5, PROP_KEYFRAME_FRAME, BorrowedValue::Unsigned(50)));
        assert!(table.set_part_property(5, PROP_KEYFRAME_HAPTIC_DURATION_MS, BorrowedValue::Unsigned(20)));
        assert!(table.set_part_property(5, PROP_KEYFRAME_HAPTIC_INTENSITY, BorrowedValue::Number(0.7)));
        // Slot 1
        assert!(table.create_part(6, MotionPart::KeyedObject, Some(1)));
        assert!(table.set_part_property(6, PROP_KEYED_OBJECT_ID, BorrowedValue::Unsigned(1)));
        assert!(table.create_part(7, MotionPart::KeyedProperty, Some(6)));
        assert!(table.set_part_property(7, PROP_KEYED_PROPERTY_KEY, BorrowedValue::Unsigned(0)));
        assert!(table.create_part(8, MotionPart::KeyFrameHaptic, Some(7)));
        assert!(table.set_part_property(8, PROP_KEYFRAME_FRAME, BorrowedValue::Unsigned(0)));
        assert!(table.set_part_property(8, PROP_KEYFRAME_HAPTIC_DURATION_MS, BorrowedValue::Unsigned(500)));
        assert!(table.set_part_property(8, PROP_KEYFRAME_HAPTIC_INTENSITY, BorrowedValue::Number(0.8)));
        assert!(table.create_part(9, MotionPart::KeyFrameHaptic, Some(7)));
        assert!(table.set_part_property(9, PROP_KEYFRAME_FRAME, BorrowedValue::Unsigned(50)));
        assert!(table.set_part_property(9, PROP_KEYFRAME_HAPTIC_DURATION_MS, BorrowedValue::Unsigned(25)));
        assert!(table.set_part_property(9, PROP_KEYFRAME_HAPTIC_INTENSITY, BorrowedValue::Number(0.9)));

        assert!(table.play(100, 1, vec![Some(parent_idx), Some(child_idx)], Some(parent_idx)));

        // Step 0: both owners fire at 0ms under distinct owner_ids.
        let _ = table.advance(0.0, &tree, &mut haptics, |_, _| None, &mut writes, &mut exits);
        let cmds0 = haptics.take_pending();
        assert_eq!(cmds0.len(), 2, "both grouped exit owners must fire: {cmds0:?}");
        let owner_parent = match cmds0[0].kind {
            EngineHapticCommandKind::Pulses { owner_id, .. } => owner_id,
            ref other => panic!("expected Pulses for parent, got {other:?}"),
        };
        let owner_child = match cmds0[1].kind {
            EngineHapticCommandKind::Pulses { owner_id, .. } => owner_id,
            ref other => panic!("expected Pulses for child, got {other:?}"),
        };
        assert_ne!(owner_parent, owner_child);

        // Hide child_idx via CSS visibility: hidden -> ONLY child's owner stops;
        // parent's 50ms pulse still fires while child's 50ms pulse is suppressed.
        tree.flags[child_idx.as_usize()].insert(NodeFlags::HIDDEN_IN_PLACE);
        haptics.advance_clock(0.060);
        let _ = table.advance(0.060, &tree, &mut haptics, |_, _| None, &mut writes, &mut exits);
        let cmds1 = haptics.take_pending();
        assert!(
            cmds1.iter().any(|c| matches!(c.kind, EngineHapticCommandKind::Stop { owner_id } if owner_id == owner_child)),
            "hiding child must stop child's haptic owner: {cmds1:?}"
        );
        assert!(
            !cmds1.iter().any(|c| matches!(c.kind, EngineHapticCommandKind::Stop { owner_id } if owner_id == owner_parent)),
            "hiding child must NOT stop parent's haptic owner: {cmds1:?}"
        );
        assert!(
            cmds1.iter().any(|c| matches!(&c.kind, EngineHapticCommandKind::Pulses { owner_id, pulses } if *owner_id == owner_parent && pulses.len() == 1 && pulses[0].duration_ms == 20)),
            "parent's 50ms pulse must still fire: {cmds1:?}"
        );
        assert!(
            !cmds1.iter().any(|c| matches!(&c.kind, EngineHapticCommandKind::Pulses { owner_id, .. } if *owner_id == owner_child)),
            "hidden child's 50ms pulse must be suppressed: {cmds1:?}"
        );
    }

    #[test]
    fn haptic_follow_forward_reverse_rest_overshoot_jitter_and_teardown_resets() {
        use crate::haptic::EngineHapticCommandKind;
        use crate::tree::NodeKind;

        let mut table = MotionTable::new();
        let mut tree = TreeTable::new(1);
        let mut haptics = HapticQueue::new();
        let mut writes = Vec::new();
        let mut exits = Vec::new();

        let src_id = tree.create_node(
            NodeIdx::ROOT,
            None,
            NodeKind::Box,
            409,
            1,
            crate::id::StackingCtxId::ROOT,
        );
        let host_id = tree.create_node(
            NodeIdx::ROOT,
            None,
            NodeKind::Box,
            409,
            2,
            crate::id::StackingCtxId::ROOT,
        );
        let src_idx = src_id.idx;
        let host_idx = host_id.idx;

        // Follow animation: fps=1000, duration=1000, range=[0, 100], pulses at 0ms, 500ms, 1000ms.
        let anim_id = add_haptic_anim(
            &mut table,
            10,
            1000,
            1000,
            0,
            1.0,
            0,
            &[(0, 20, 0.5), (500, 30, 0.8), (1000, 500, 0.9)],
        );
        assert!(table.create_part(30, MotionPart::Follow, Some(anim_id)));
        assert!(table.set_part_property(30, PROP_FOLLOW_AXIS, BorrowedValue::Unsigned(0)));
        assert!(table.set_part_property(30, PROP_FOLLOW_RANGE_UNIT, BorrowedValue::Unsigned(0)));
        assert!(table.set_part_property(30, PROP_FOLLOW_RANGE_START, BorrowedValue::Number(0.0)));
        assert!(table.set_part_property(30, PROP_FOLLOW_RANGE_END, BorrowedValue::Number(100.0)));

        assert!(table.play_follow(200, anim_id, vec![Some(host_idx)], Some(src_idx)));

        let mut pos = 0.0f32;
        // 1. Mount / first sample at pos=0 (pulse sits at 0ms): ZERO haptics.
        let _ = table.advance(0.0, &tree, &mut haptics, |_, _| Some((pos, 100.0)), &mut writes, &mut exits);
        assert!(haptics.take_pending().is_empty(), "mount at 0ms must not emit pulse");

        // 2. Rest at pos=0 and negative overscroll: ZERO haptics.
        for sample_pos in [0.0, -25.0, -50.0, 0.0] {
            pos = sample_pos;
            haptics.advance_clock(0.016);
            let _ = table.advance(0.016, &tree, &mut haptics, |_, _| Some((pos, 100.0)), &mut writes, &mut exits);
            assert!(haptics.take_pending().is_empty(), "rest/overscroll at {sample_pos} must be silent");
        }

        // 3. Forward scrub 0 -> 50 over 16ms: crosses 500ms pulse once at eval_offset_ms == 16.0.
        pos = 50.0;
        haptics.advance_clock(0.016);
        let _ = table.advance(0.016, &tree, &mut haptics, |_, _| Some((pos, 100.0)), &mut writes, &mut exits);
        let fwd1 = haptics.take_pending();
        assert_eq!(fwd1.len(), 1);
        match &fwd1[0].kind {
            EngineHapticCommandKind::Pulses { pulses, .. } => {
                assert_eq!(pulses.len(), 1);
                assert_eq!(pulses[0].duration_ms, 30);
                assert!((pulses[0].eval_offset_ms - 16.0).abs() < 1e-3);
            }
            other => panic!("expected Pulses at 500ms, got {other:?}"),
        }

        // 4. Micro-jitter around 50 (< EPS = 1e-5 in timeline seconds => < 1e-3 in [0..100]): silent!
        for jitter in [50.0001, 50.0, 49.9999, 50.0] {
            pos = jitter;
            haptics.advance_clock(0.016);
            let _ = table.advance(0.016, &tree, &mut haptics, |_, _| Some((pos, 100.0)), &mut writes, &mut exits);
            assert!(haptics.take_pending().is_empty(), "sub-EPS jitter at {jitter} must be silent");
        }

        // 5. Continue forward 50 -> 100: fires ONLY 1000ms pulse (not 500ms again).
        pos = 100.0;
        haptics.advance_clock(0.016);
        let _ = table.advance(0.016, &tree, &mut haptics, |_, _| Some((pos, 100.0)), &mut writes, &mut exits);
        let fwd2 = haptics.take_pending();
        assert_eq!(fwd2.len(), 1);
        let owner_id = match &fwd2[0].kind {
            EngineHapticCommandKind::Pulses { owner_id, pulses } => {
                assert_eq!(pulses.len(), 1);
                assert_eq!(pulses[0].duration_ms, 500);
                *owner_id
            }
            other => panic!("expected Pulses at 1000ms, got {other:?}"),
        };

        // 6. Positive overshoot past rangeEnd (100 -> 140 -> 180 -> 100): clamped at 1.0 -> silent!
        for over in [140.0, 180.0, 100.0] {
            pos = over;
            haptics.advance_clock(0.016);
            let _ = table.advance(0.016, &tree, &mut haptics, |_, _| Some((pos, 100.0)), &mut writes, &mut exits);
            assert!(haptics.take_pending().is_empty(), "overshoot at {over} must be silent");
        }

        // 7. Reverse scrub 100 -> 0 in 80ms: fires 500ms (40ms, 30ms dur) then 0ms (80ms, 20ms dur), never re-firing 1000ms.
        pos = 0.0;
        haptics.advance_clock(0.080);
        let _ = table.advance(0.080, &tree, &mut haptics, |_, _| Some((pos, 100.0)), &mut writes, &mut exits);
        let rev = haptics.take_pending();
        assert_eq!(rev.len(), 1);
        match &rev[0].kind {
            EngineHapticCommandKind::Pulses { pulses, .. } => {
                assert_eq!(pulses.len(), 2, "expected 500ms then 0ms on reverse scrub: {pulses:?}");
                assert_eq!(pulses[0].duration_ms, 30);
                assert!((pulses[0].eval_offset_ms - 40.0).abs() < 1e-3);
                assert_eq!(pulses[1].duration_ms, 20);
                assert!((pulses[1].eval_offset_ms - 80.0).abs() < 1e-3);
            }
            other => panic!("expected reverse Pulses, got {other:?}"),
        }

        // 8. Trigger long 500ms pulse at 100, then BindSource(None) -> stops active owner & resets last_time.
        pos = 100.0;
        haptics.advance_clock(0.016);
        let _ = table.advance(0.016, &tree, &mut haptics, |_, _| Some((pos, 100.0)), &mut writes, &mut exits);
        let _ = haptics.take_pending();
        assert!(table.bind_source(200, None, &mut haptics));
        let stop_unbind = haptics.take_pending();
        assert!(
            stop_unbind.iter().any(|c| matches!(c.kind, EngineHapticCommandKind::Stop { owner_id: id } if id == owner_id)),
            "BindSource(None) must stop active follow haptic owner: {stop_unbind:?}"
        );
        // Re-bind at pos=100: first sample silently anchors last_time (zero pulses!).
        assert!(table.bind_source(200, Some(src_idx), &mut haptics));
        haptics.advance_clock(0.016);
        let _ = table.advance(0.016, &tree, &mut haptics, |_, _| Some((100.0, 100.0)), &mut writes, &mut exits);
        assert!(haptics.take_pending().is_empty(), "first sample after re-bind must be silent");

        // 9. Sleep while active pulse is playing -> stops owner and resets last_time.
        haptics.advance_clock(0.016);
        let _ = table.advance(0.016, &tree, &mut haptics, |_, _| Some((0.0, 100.0)), &mut writes, &mut exits);
        let _ = haptics.take_pending();
        haptics.advance_clock(0.016);
        let _ = table.advance(0.016, &tree, &mut haptics, |_, _| Some((100.0, 100.0)), &mut writes, &mut exits);
        let sleep_owner_id = match &haptics.take_pending()[0].kind {
            EngineHapticCommandKind::Pulses { owner_id, .. } => *owner_id,
            other => panic!("expected Pulses before Sleep, got {other:?}"),
        };
        assert!(table.set_motion_sleep(200, true, &mut haptics));
        let stop_sleep = haptics.take_pending();
        assert!(
            stop_sleep.iter().any(|c| matches!(c.kind, EngineHapticCommandKind::Stop { owner_id: id } if id == sleep_owner_id)),
            "Sleep must stop active follow haptic owner: {stop_sleep:?}"
        );
        assert!(table.set_motion_sleep(200, false, &mut haptics));
        // Wake at pos=0 (jumped from 100 while asleep): must NOT fire phantom pulses!
        haptics.advance_clock(0.016);
        let _ = table.advance(0.016, &tree, &mut haptics, |_, _| Some((0.0, 100.0)), &mut writes, &mut exits);
        assert!(haptics.take_pending().is_empty(), "wake after sleep must silently anchor last_time");

        // 10. Keyboard-avoidance `resample_scroll_follows` snapping 0 -> 80 across 50ms pulse:
        //     silently resyncs last_time = Some(0.8) so neither resample nor next advance fires!
        table.resample_scroll_follows(|_, _| Some((80.0, 100.0)), &mut writes);
        assert!(haptics.take_pending().is_empty());
        haptics.advance_clock(0.016);
        let _ = table.advance(0.016, &tree, &mut haptics, |_, _| Some((80.0, 100.0)), &mut writes, &mut exits);
        assert!(haptics.take_pending().is_empty(), "advance after resample_scroll_follows must emit zero phantom haptics");

        // 11. Dead source teardown via `unbind_dead_follow_sources` stops active owner & resets last_time.
        haptics.advance_clock(0.016);
        let _ = table.advance(0.016, &tree, &mut haptics, |_, _| Some((100.0, 100.0)), &mut writes, &mut exits);
        let dead_owner_id = match &haptics.take_pending()[0].kind {
            EngineHapticCommandKind::Pulses { owner_id, .. } => *owner_id,
            other => panic!("expected Pulses before dead source teardown, got {other:?}"),
        };
        let mut retired = Vec::new();
        tree.drop_subtree(src_idx, &mut retired);
        table.unbind_dead_follow_sources(&tree, &mut haptics);
        let stop_dead = haptics.take_pending();
        assert!(
            stop_dead.iter().any(|c| matches!(c.kind, EngineHapticCommandKind::Stop { owner_id: id } if id == dead_owner_id)),
            "unbind_dead_follow_sources must stop active follow haptic owner: {stop_dead:?}"
        );
    }
}
