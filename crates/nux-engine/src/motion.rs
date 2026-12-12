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

use std::collections::HashMap;
use std::ops::Range;

use nuxie_render_api::ColorInt;

use crate::id::{CommandId, NodeIdx};
use crate::nxcb::BorrowedValue;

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

pub const PROP_PROP_TRANSITION_KEY: u16 = 60033;
pub const PROP_PROP_TRANSITION_DURATION: u16 = 60034;
pub const PROP_PROP_TRANSITION_DELAY: u16 = 60035;
pub const PROP_PROP_TRANSITION_INTERP_ID: u16 = 60036;
pub const PROP_PROP_TRANSITION_REDUCIBLE: u16 = 60037;
pub const PROP_TRANSITION_IS_HOLD: u16 = 60023;

/// Schema property keys for animations & keyframes.
pub const PROP_KEYED_OBJECT_ID: u16 = 51;
pub const PROP_KEYED_PROPERTY_KEY: u16 = 53;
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
            TYPE_STATE_TRANSITION => Some(Self::Transition),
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
}

#[derive(Clone, Copy, Debug)]
struct RawKeyFrame {
    frame: u32,
    interp_type: u8,
    interp_id: u32,
    f32_val: f32,
    u32_val: u32,
    bool_val: bool,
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
    tracks: Vec<TrackDef>,
    /// Contiguous SoA keyframe slabs shared across all tracks in this animation.
    kf_frames: Vec<u32>,
    kf_interp_type: Vec<u8>,
    kf_interp_id: Vec<u32>,
    kf_f32: Vec<f32>,
    kf_u32: Vec<u32>,
    kf_bool: Vec<bool>,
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
            tracks: Vec::new(),
            kf_frames: Vec::new(),
            kf_interp_type: Vec::new(),
            kf_interp_id: Vec::new(),
            kf_f32: Vec::new(),
            kf_u32: Vec::new(),
            kf_bool: Vec::new(),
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
            self.work_end as f32 / fps
        } else {
            self.duration as f32 / fps
        }
    }

    fn duration_seconds(&self) -> f32 {
        (self.end_seconds() - self.start_seconds()).max(0.0)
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SmStateKind {
    Entry,
    Any,
    Exit,
    Animation(u32), // AnimationDef index (or u32::MAX if unset)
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
    conditions: Vec<usize>,
    fire_events: Vec<usize>,
}

#[derive(Clone, Debug)]
struct SmStateDef {
    cmd_id: CommandId,
    kind: SmStateKind,
    transitions: Vec<usize>,
    fire_events: Vec<usize>,
}

#[derive(Clone, Debug)]
struct SmLayerDef {
    states: Vec<usize>,
    has_holds: bool,
}

struct StateMachineDef {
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
struct SmLayerRuntime {
    layer_idx: usize,
    current_state: Option<usize>,
    state_time: f32,
    from_state: Option<(usize, f32)>,
    mix_elapsed: f32,
    mix_duration: f32,
    mix_interp_type: u8,
    mix_interp_id: u32,
    owes_pose: bool,
}

enum PlayingKind {
    Animation {
        def_idx: usize,
        time: f32,
        direction: f32,
        finished: bool,
        exit_element: Option<NodeIdx>,
    },
    Follow {
        def_idx: usize,
        source: Option<NodeIdx>,
        needs_reset: bool,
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
    targets: Vec<Option<NodeIdx>>,
    event_targets: Vec<Option<usize>>,
    kind: PlayingKind,
}

/// Authored `PropertyTransition` (60005) spec attached under a target node.
#[derive(Clone, Copy, Debug)]
pub struct PropertyTransitionSpec {
    pub alive: bool,
    pub node: NodeIdx,
    pub target: NodeIdx,
    pub property_key: u16,
    pub duration: f32,
    pub delay: f32,
    pub interp_idx: Option<u32>,
    pub reducible: bool,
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
    reducible: bool,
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
        match self.progress_at(self.elapsed) {
            None => self.start,
            Some(f) => self.start.lerp(self.end, self.output(f)),
        }
    }

    fn is_done(&self) -> bool {
        let active = self.elapsed - self.delay;
        if active < 0.0 {
            return false;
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
                    active as f64 >= rest
                } else {
                    active >= self.duration
                }
            }
            _ => active >= self.duration,
        }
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

    def_map: HashMap<CommandId, DefHandle>,
    /// Active playing motions indexed by `CommandId`.
    playing: Vec<PlayingMotion>,
    motion_map: HashMap<CommandId, usize>,
    /// Standalone spring transitions (Magic Move).
    transitions: Vec<SpringTransition>,
    /// Authored `PropertyTransition` specs (zero cost when empty).
    prop_specs: Vec<PropertyTransitionSpec>,
    free_prop_specs: Vec<u32>,
    /// Running CSS property transitions (ticked before animations).
    running_prop_transitions: Vec<RunningPropertyTransition>,

    /// Reusable scratch buffer for blended writes within a single StateMachine layer.
    blend_scratch: Vec<(NodeIdx, u16, MotionValue)>,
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
            def_map: HashMap::new(),
            playing: Vec::new(),
            motion_map: HashMap::new(),
            transitions: Vec::new(),
            prop_specs: Vec::new(),
            free_prop_specs: Vec::new(),
            running_prop_transitions: Vec::new(),
            blend_scratch: Vec::new(),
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
                                match st.kind {
                                    SmStateKind::Entry => true,
                                    SmStateKind::Exit | SmStateKind::Any => false,
                                    SmStateKind::Animation(aidx) => {
                                        let Some(anim) = self.animations.get(aidx as usize) else {
                                            return false;
                                        };
                                        match anim.loop_mode {
                                            LoopMode::Loop | LoopMode::PingPong => true,
                                            LoopMode::OneShot => {
                                                let start = anim.start_seconds();
                                                let end = anim.end_seconds();
                                                if anim.speed >= 0.0 {
                                                    layer.state_time + 1e-5 < end
                                                } else {
                                                    layer.state_time - 1e-5 > start
                                                }
                                            }
                                        }
                                    }
                                }
                            })
                        }
                    }
            })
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

    pub fn retire_property_transition(&mut self, id: u32) {
        if let Some(spec) = self.prop_specs.get_mut(id as usize)
            && spec.alive
        {
            let target = spec.target;
            let key = spec.property_key;
            spec.alive = false;
            self.free_prop_specs.push(id);
            self.running_prop_transitions
                .retain(|r| !(r.target == target && r.property == key));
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
        let changed = match (property, value) {
            (PROP_PROP_TRANSITION_KEY, BorrowedValue::Unsigned(v)) => {
                let k = v as u16;
                let c = spec.property_key != k;
                if c {
                    cancel_running = Some((spec.target, spec.property_key));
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
            _ => false,
        };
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
        if self.prop_specs.is_empty() {
            return None;
        }
        let spec = self
            .prop_specs
            .iter()
            .rev()
            .find(|s| s.alive && s.target == target && s.property_key == property)
            .copied()?;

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
            let existing = self.running_prop_transitions[pos];
            if existing.end == new_value {
                return Some(existing.current_value());
            }
            let shown = existing.current_value();
            if shown == new_value {
                self.running_prop_transitions.swap_remove(pos);
                return None;
            }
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
                duration: if is_physics_spring {
                    duration
                } else {
                    duration * shortening
                },
                interp,
                reducible: spec.reducible,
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
            reducible: spec.reducible,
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

    #[inline]
    pub fn active_property_transition_count(&self) -> usize {
        self.running_prop_transitions.len()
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
            | MotionPart::KeyFrameCallback => {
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
                    states: Vec::new(),
                    has_holds: false,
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
            | MotionPart::ExitState => {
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
                    _ => SmStateKind::Animation(u32::MAX),
                };
                let state_idx = self.sm_states.len();
                self.sm_states.push(SmStateDef {
                    cmd_id: id,
                    kind,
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
                }
                false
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
            _ => false,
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
                sorted.sort_by_key(|k| k.frame);
                let start = kf_frames.len() as u32;
                for kf in sorted {
                    kf_frames.push(kf.frame);
                    kf_interp_type.push(kf.interp_type);
                    kf_interp_id.push(kf.interp_id);
                    kf_f32.push(kf.f32_val);
                    kf_u32.push(kf.u32_val);
                    kf_bool.push(kf.bool_val);
                }
                let end = kf_frames.len() as u32;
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
            let Some(layer_states) = self.sm_layers.get(layer_idx).map(|l| l.states.clone()) else {
                continue;
            };
            let mut layer_has_holds = false;
            for &state_idx in &layer_states {
                if let Some(st) = self.sm_states.get(state_idx) {
                    if let SmStateKind::Animation(aidx) = st.kind
                        && aidx != u32::MAX
                    {
                        anims_to_compile.push(aidx as usize);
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
                    let trans = st.transitions.clone();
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
                let start = self
                    .animations
                    .get(def_idx)
                    .map_or(0.0, AnimationDef::start_seconds);
                let speed = self.animations.get(def_idx).map_or(1.0, |a| a.speed);
                PlayingKind::Animation {
                    def_idx,
                    time: start,
                    direction: if speed < 0.0 { -1.0 } else { 1.0 },
                    finished: false,
                    exit_element,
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
                                self.sm_states
                                    .get(sid)
                                    .is_some_and(|s| s.kind == SmStateKind::Entry)
                            })
                        });
                        SmLayerRuntime {
                            layer_idx,
                            current_state: entry,
                            state_time: 0.0,
                            from_state: None,
                            mix_elapsed: 0.0,
                            mix_duration: 0.0,
                            mix_interp_type: 1,
                            mix_interp_id: u32::MAX,
                            owes_pose: false,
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
        self.playing.push(PlayingMotion {
            alive: true,
            asleep: false,
            motion_id,
            targets,
            event_targets,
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
        self.playing.push(PlayingMotion {
            alive: true,
            asleep: false,
            motion_id,
            targets,
            event_targets: Vec::new(),
            kind: PlayingKind::Follow {
                def_idx,
                source,
                needs_reset: source.is_none(),
            },
        });
        self.motion_map.insert(motion_id, slot);
        true
    }

    pub fn bind_source(&mut self, motion_id: CommandId, source: Option<NodeIdx>) -> bool {
        let Some(&slot) = self.motion_map.get(&motion_id) else {
            return false;
        };
        if let Some(m) = self.playing.get_mut(slot)
            && m.alive
            && let PlayingKind::Follow {
                source: s,
                needs_reset,
                ..
            } = &mut m.kind
        {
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
    pub fn unbind_dead_follow_sources(&mut self, tree: &crate::tree::TreeTable) {
        for m in &mut self.playing {
            if !m.alive {
                continue;
            }
            if let PlayingKind::Follow {
                source,
                needs_reset,
                ..
            } = &mut m.kind
                && let Some(src) = *source
                && !tree.is_idx_alive(src)
            {
                *source = None;
                *needs_reset = true;
            }
        }
    }

    pub fn set_motion_sleep(&mut self, motion_id: CommandId, asleep: bool) -> bool {
        let Some(&slot) = self.motion_map.get(&motion_id) else {
            return false;
        };
        if let Some(m) = self.playing.get_mut(slot)
            && m.alive
        {
            m.asleep = asleep;
            return true;
        }
        false
    }

    pub fn end_motion(&mut self, motion_id: CommandId) -> bool {
        let Some(slot) = self.motion_map.remove(&motion_id) else {
            return false;
        };
        if let Some(m) = self.playing.get_mut(slot)
            && m.alive
        {
            m.alive = false;
            return true;
        }
        false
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
    pub fn advance<F>(
        &mut self,
        dt: f32,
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
                self.running_prop_transitions.swap_remove(pti);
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
                        let PlayingKind::Animation {
                            def_idx,
                            time,
                            direction,
                            finished,
                            exit_element,
                        } = &mut self.playing[mi].kind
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
                            let delta = dt * anim.speed.abs() * *direction;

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
                                    if span > 0.0 {
                                        *time = start + (*time - start).rem_euclid(span);
                                    } else {
                                        *time = start;
                                    }
                                }
                                LoopMode::PingPong => {
                                    if span > 0.0 {
                                        if *time > end {
                                            *time = end - (*time - end).min(span);
                                            *direction = -1.0;
                                        } else if *time < start {
                                            *time = start + (start - *time).min(span);
                                            *direction = 1.0;
                                        }
                                    } else {
                                        *time = start;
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
                    let eval_time = if let Some(src_node) = source {
                        let Some((position, travel)) = sample_follow_source(src_node, follow.axis)
                        else {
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
                        anim.start_seconds() + progress * anim.duration_seconds()
                    } else if reset_now {
                        anim.start_seconds()
                    } else {
                        continue;
                    };
                    eval_animation_tracks(
                        anim,
                        &self.interpolators,
                        &self.playing[mi].targets,
                        eval_time,
                        out_writes,
                    );
                }
                _ => {
                    if self.advance_state_machine_slot(mi, dt, out_writes) {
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
            let done = match tr.spring {
                InterpolatorDef::Spring {
                    stiffness,
                    damping,
                    mass,
                    ..
                } if stiffness > 0.0 => {
                    tr.elapsed as f64 >= spring_rest_time(stiffness, damping, mass)
                }
                _ => factor >= 1.0,
            };
            if done {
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
        out_writes: &mut Vec<PropertyWrite>,
    ) -> bool {
        let PlayingMotion {
            motion_id,
            targets,
            event_targets,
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
        let step_dt = if *started { dt } else { 0.0 };
        *started = true;
        let mut sm_owes_time = false;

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
            let is_held = if layer_has_holds {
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
                layer.current_state.is_some_and(check_state_held)
                    || layer
                        .from_state
                        .is_some_and(|(from_sid, _)| check_state_held(from_sid))
            } else {
                false
            };

            // 1. Evaluate transitions from Entry, AnyState, or current_state.
            let any_state = self.sm_layers.get(layer.layer_idx).and_then(|l| {
                l.states.iter().copied().find(|&sid| {
                    self.sm_states
                        .get(sid)
                        .is_some_and(|s| s.kind == SmStateKind::Any)
                })
            });

            let pick_transition = |cur_state: Option<usize>,
                                   state_time: f32,
                                   held: bool|
             -> Option<usize> {
                for candidate_state in [any_state, cur_state].into_iter().flatten() {
                    let Some(st) = self.sm_states.get(candidate_state) else {
                        continue;
                    };
                    for &tr_idx in &st.transitions {
                        let Some(tr) = self.sm_transitions.get(tr_idx) else {
                            continue;
                        };
                        if tr.is_hold || (tr.flags & TRANSITION_FLAG_DISABLED) != 0 {
                            continue;
                        }
                        let Some(dest) = tr.state_to_idx else {
                            continue;
                        };
                        if Some(dest) == cur_state && st.kind == SmStateKind::Any {
                            continue;
                        }
                        if (tr.flags & TRANSITION_FLAG_ENABLE_EXIT_TIME) != 0 {
                            if held {
                                continue;
                            }
                            if let SmStateKind::Animation(aidx) = st.kind
                                && let Some(anim) = self.animations.get(aidx as usize)
                            {
                                let dur = anim.duration_seconds();
                                let exit_sec =
                                    if (tr.flags & TRANSITION_FLAG_EXIT_TIME_IS_PERCENTAGE) != 0 {
                                        anim.start_seconds() + dur * (tr.exit_time as f32 / 100.0)
                                    } else {
                                        anim.start_seconds() + tr.exit_time as f32 / 1000.0
                                    };
                                if state_time + 1e-5 < exit_sec {
                                    continue;
                                }
                            }
                        }
                        let all_met = tr.conditions.iter().all(|&cidx| {
                            self.sm_conditions
                                .get(cidx)
                                .is_some_and(|c| eval_condition(c, inputs))
                        });
                        if all_met {
                            return Some(tr_idx);
                        }
                    }
                }
                None
            };

            let mut entered_fresh = first_step;
            if let Some(tr_idx) = pick_transition(layer.current_state, layer.state_time, is_held)
                && let Some(tr) = self.sm_transitions.get(tr_idx)
                && let Some(dest) = tr.state_to_idx
            {
                let prev = layer.current_state;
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
                        .and_then(|s| match s.kind {
                            SmStateKind::Animation(aidx) => self
                                .animations
                                .get(aidx as usize)
                                .map(AnimationDef::duration_seconds),
                            _ => None,
                        })
                        .unwrap_or(0.0);
                    tr.duration_ms as f32 / 100.0 * from_dur
                } else {
                    tr.duration_ms as f32 / 1000.0
                };
                if mix_dur > 0.0
                    && let Some(p) = prev
                    && matches!(
                        self.sm_states.get(p).map(|s| s.kind),
                        Some(SmStateKind::Animation(_))
                    )
                {
                    layer.from_state = Some((p, layer.state_time));
                    layer.mix_elapsed = 0.0;
                    layer.mix_duration = mix_dur;
                    layer.mix_interp_type = tr.interp_type;
                    layer.mix_interp_id = tr.interp_id;
                } else {
                    layer.from_state = None;
                    layer.mix_duration = 0.0;
                }
                layer.current_state = Some(dest);
                layer.state_time = match self.sm_states.get(dest).map(|s| s.kind) {
                    Some(SmStateKind::Animation(aidx)) => self
                        .animations
                        .get(aidx as usize)
                        .map_or(0.0, AnimationDef::start_seconds),
                    _ => 0.0,
                };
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
            }

            // While held: freeze clocks and emit zero writes; layer owes its pose until release.
            if is_held {
                layer.owes_pose = true;
                continue;
            }
            layer.owes_pose = false;

            // 2. Advance active state time (and cross-fade mix if blending), firing callback cues.
            let mut raw_after_advance = layer.state_time;
            if let Some(cur_sid) = layer.current_state
                && let Some(st) = self.sm_states.get(cur_sid)
                && let SmStateKind::Animation(aidx) = st.kind
                && let Some(anim) = self.animations.get(aidx as usize)
            {
                let start = anim.start_seconds();
                let end = anim.end_seconds();
                let span = (end - start).max(0.0);
                let prev_time = layer.state_time;
                raw_after_advance = prev_time + step_dt * anim.speed;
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
                        if (anim.speed >= 0.0 && layer.state_time + 1e-5 < end)
                            || (anim.speed < 0.0 && layer.state_time - 1e-5 > start)
                        {
                            sm_owes_time = true;
                        }
                    }
                    LoopMode::Loop if span > 0.0 => {
                        layer.state_time = start + (raw_after_advance - start).rem_euclid(span);
                        if raw_after_advance >= end - 1e-5 {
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
                        sm_owes_time = true;
                    }
                    LoopMode::PingPong if span > 0.0 => {
                        let cycle = 2.0 * span;
                        layer.state_time = start + (raw_after_advance - start).rem_euclid(cycle);
                        sm_owes_time = true;
                    }
                    _ => {}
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
                    1.0
                } else {
                    sm_owes_time = true;
                    eased
                }
            } else {
                1.0
            };

            let eval_time_for = |anim: &AnimationDef, t: f32| -> f32 {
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
            };

            // 3. Emit blended or unblended animation writes.
            if mix < 1.0
                && let Some((from_sid, from_time)) = layer.from_state
                && let Some(SmStateKind::Animation(from_aidx)) =
                    self.sm_states.get(from_sid).map(|s| s.kind)
                && let Some(cur_sid) = layer.current_state
                && let Some(SmStateKind::Animation(to_aidx)) =
                    self.sm_states.get(cur_sid).map(|s| s.kind)
                && let (Some(from_anim), Some(to_anim)) = (
                    self.animations.get(from_aidx as usize),
                    self.animations.get(to_aidx as usize),
                )
            {
                self.blend_scratch.clear();
                let mut tmp_from = Vec::new();
                let mut tmp_to = Vec::new();
                eval_animation_tracks(
                    from_anim,
                    &self.interpolators,
                    targets,
                    eval_time_for(from_anim, from_time),
                    &mut tmp_from,
                );
                eval_animation_tracks(
                    to_anim,
                    &self.interpolators,
                    targets,
                    eval_time_for(to_anim, layer.state_time),
                    &mut tmp_to,
                );
                for w in &tmp_from {
                    self.blend_scratch.push((w.target, w.property, w.value));
                }
                for w in &tmp_to {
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
                    out_writes.push(PropertyWrite {
                        target,
                        property,
                        value,
                    });
                }
            } else if let Some(cur_sid) = layer.current_state
                && let Some(SmStateKind::Animation(aidx)) =
                    self.sm_states.get(cur_sid).map(|s| s.kind)
                && let Some(anim) = self.animations.get(aidx as usize)
            {
                eval_animation_tracks(
                    anim,
                    &self.interpolators,
                    targets,
                    eval_time_for(anim, layer.state_time),
                    out_writes,
                );
            }

            // 4. Post-advance exit-time transition chain (carrying leftover dt across
            //    short/instant states like `playing -> restoring(1ms) -> done` so a coarse
            //    step crosses mid-animation cues AND fires `done`'s `animationend` in the
            //    same advance, matching upstream Rive).
            if step_dt > 0.0 {
                let mut cur_raw = raw_after_advance;
                for _ in 0..8 {
                    let Some(tr_idx) = pick_transition(layer.current_state, cur_raw, is_held)
                    else {
                        break;
                    };
                    let Some(tr) = self.sm_transitions.get(tr_idx) else {
                        break;
                    };
                    if (tr.flags & TRANSITION_FLAG_ENABLE_EXIT_TIME) == 0 {
                        break;
                    }
                    let Some(dest) = tr.state_to_idx else {
                        break;
                    };
                    let prev = layer.current_state;
                    let exit_sec = prev
                        .and_then(|p| self.sm_states.get(p))
                        .and_then(|st| match st.kind {
                            SmStateKind::Animation(aidx) => {
                                let anim = self.animations.get(aidx as usize)?;
                                let dur = anim.duration_seconds();
                                Some(
                                    if (tr.flags & TRANSITION_FLAG_EXIT_TIME_IS_PERCENTAGE) != 0 {
                                        anim.start_seconds() + dur * (tr.exit_time as f32 / 100.0)
                                    } else {
                                        anim.start_seconds() + tr.exit_time as f32 / 1000.0
                                    },
                                )
                            }
                            _ => None,
                        })
                        .unwrap_or(cur_raw);
                    let leftover_dt = (cur_raw - exit_sec).max(0.0);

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
                    layer.mix_duration = 0.0;
                    layer.current_state = Some(dest);
                    let dest_start = match self.sm_states.get(dest).map(|s| s.kind) {
                        Some(SmStateKind::Animation(aidx)) => self
                            .animations
                            .get(aidx as usize)
                            .map_or(0.0, AnimationDef::start_seconds),
                        _ => 0.0,
                    };
                    layer.state_time = dest_start;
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
                    if let Some(SmStateKind::Animation(aidx)) =
                        self.sm_states.get(dest).map(|s| s.kind)
                        && let Some(anim) = self.animations.get(aidx as usize)
                    {
                        let start = anim.start_seconds();
                        let end = anim.end_seconds();
                        let next_raw = dest_start + leftover_dt * anim.speed;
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
                            _ => {
                                layer.state_time = next_raw;
                            }
                        }
                        eval_animation_tracks(
                            anim,
                            &self.interpolators,
                            targets,
                            eval_time_for(anim, layer.state_time),
                            out_writes,
                        );
                        cur_raw = next_raw;
                        if anim.loop_mode != LoopMode::OneShot
                            || (anim.speed >= 0.0 && layer.state_time + 1e-5 < end)
                        {
                            sm_owes_time = true;
                        }
                    } else {
                        break;
                    }
                }
            }
        }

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
    let lo = prev_time.min(curr_time);
    let hi = prev_time.max(curr_time);
    if !include_start && (hi - lo) <= 1e-7 {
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
            let hit = if include_start && (kf_sec - lo).abs() <= EPS {
                true
            } else {
                kf_sec > lo + EPS && kf_sec <= hi + EPS
            };
            if hit {
                out_reported.push(ev.name.clone());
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
        if track.kind == TrackKind::Callback {
            continue;
        }
        let Some(Some(target)) = targets.get(track.slot as usize).copied() else {
            continue;
        };
        let start = track.range.start as usize;
        let end = track.range.end as usize;
        if start >= end {
            continue;
        }
        let frames = &anim.kf_frames[start..end];
        let value = if frames.len() == 1 || frame_f <= frames[0] as f32 {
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
        };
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
        TrackKind::Callback => MotionValue::Unsigned(0),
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

/// Exact 64-bit damped harmonic oscillator rest time (matches `spring_interpolator.rs`).
pub fn spring_rest_time(stiffness: f32, damping: f32, mass: f32) -> f64 {
    let k = (stiffness as f64).max(1e-6);
    let m = (mass as f64).max(1e-6);
    let c = (damping as f64).max(0.0);
    let w = (k / m).sqrt();
    let z = c / (2.0 * (k * m).sqrt());
    oscillator_rest(w, z)
}

fn oscillator_remaining(w: f64, z: f64, t: f64) -> f64 {
    let below = 1.0 - z * z;
    if z < 1.0 && below > 0.0 {
        let wd = w * below.sqrt();
        (-z * w * t).exp() * ((wd * t).cos() + z * w * (wd * t).sin() / wd)
    } else if z > 1.0 && -below > 0.0 {
        let s = (-below).sqrt();
        let a = w / (z + s);
        let gap = 2.0 * w * s;
        (-a * t).exp() * (1.0 - a * (-gap * t).exp_m1() / gap)
    } else {
        (-w * t).exp() * (1.0 + w * t)
    }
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
}
