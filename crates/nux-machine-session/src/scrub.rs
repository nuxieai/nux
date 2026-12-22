//! Timeline inspection and keyframes scrubbing / playback hold (Goal 2 Ask A2).
//!
//! Lets a host (such as the editor timeline dock or `NuxShow`) inspect which
//! compiled engine timelines correspond to a presented component / element /
//! named block / heading, hold an instance's element(s) (or its whole
//! artboard) at an arbitrary time `t` of a `keyframes` block while paused,
//! resume playback from `t`, and release the hold back to normal running state.
//!
//! Every emitted [`Write`] and returned live engine object/motion ID is
//! translated through the page's [`IdRemap`] when the session has previously
//! run [`Session::adopt`].

use std::fmt;

use primer_plan::compact_map::{CompactMap, CompactSet, EncodedMap, EncodedSet, SortedVecMap};

use nux_machine::{CommandValue, ComponentView, Instance, InstanceView, ObjectRef, Step, Write};
use primer_plan::{
    ArmId, ComponentId, ElementId, EngineValue, ExitAnimationId, FollowId, FollowRef, MotionId, MotionTarget, ObjectId, Plan, RowId, Tables, Value,
};
use nux_scene_driver::Stacked;

use crate::adopt::{engine_path_in, nested_component_in};
use crate::session::{Presentation, Session, on_stack};

// Engine type & property keys matching `nux-runtime` / `nux-machine::made`.
const ANIMATION_NAME_PROPERTY_KEY: u16 = 55;
const LINEAR_ANIMATION_TYPE_KEY: u16 = 31;
const LINEAR_ANIMATION_FPS_PROPERTY_KEY: u16 = 56;
const LINEAR_ANIMATION_DURATION_PROPERTY_KEY: u16 = 57;
const LINEAR_ANIMATION_SPEED_PROPERTY_KEY: u16 = 58;
const LINEAR_ANIMATION_LOOP_VALUE_PROPERTY_KEY: u16 = 59;
const LINEAR_ANIMATION_WORK_START_PROPERTY_KEY: u16 = 60;
const LINEAR_ANIMATION_WORK_END_PROPERTY_KEY: u16 = 61;
const LINEAR_ANIMATION_ENABLE_WORK_AREA_PROPERTY_KEY: u16 = 62;
const LINEAR_ANIMATION_QUANTIZE_PROPERTY_KEY: u16 = 376;

const KEYED_OBJECT_TYPE_KEY: u16 = 25;
const KEYED_OBJECT_OBJECT_ID_PROPERTY_KEY: u16 = 51;
const KEYED_PROPERTY_TYPE_KEY: u16 = 26;
const KEYED_PROPERTY_KEY_PROPERTY_KEY: u16 = 53;

const KEYFRAME_FRAME_PROPERTY_KEY: u16 = 67;
const INTERPOLATING_KEYFRAME_TYPE_PROPERTY_KEY: u16 = 68;
const INTERPOLATING_KEYFRAME_INTERPOLATOR_ID_PROPERTY_KEY: u16 = 69;

const CUBIC_EASE_INTERPOLATOR_TYPE_KEY: u16 = 28;
const CUBIC_VALUE_INTERPOLATOR_TYPE_KEY: u16 = 138;
const CUBIC_X1_PROPERTY_KEY: u16 = 63;
const CUBIC_Y1_PROPERTY_KEY: u16 = 64;
const CUBIC_X2_PROPERTY_KEY: u16 = 65;
const CUBIC_Y2_PROPERTY_KEY: u16 = 66;

const KEYFRAME_DOUBLE_TYPE_KEY: u16 = 30;
const KEYFRAME_DOUBLE_VALUE_PROPERTY_KEY: u16 = 70;
const KEYFRAME_COLOR_TYPE_KEY: u16 = 37;
const KEYFRAME_COLOR_VALUE_PROPERTY_KEY: u16 = 88;
const KEYFRAME_UINT_TYPE_KEY: u16 = 450;
const KEYFRAME_UINT_VALUE_PROPERTY_KEY: u16 = 631;
const KEYFRAME_BOOL_TYPE_KEY: u16 = 84;
const KEYFRAME_BOOL_VALUE_PROPERTY_KEY: u16 = 181;
const KEYFRAME_STRING_TYPE_KEY: u16 = 142;
const KEYFRAME_STRING_VALUE_PROPERTY_KEY: u16 = 280;
const KEYFRAME_CALLBACK_TYPE_KEY: u16 = 171;
const KEYFRAME_HAPTIC_TYPE_KEY: u16 = primer_plan::KEYFRAME_HAPTIC_TYPE_KEY;
const KEYFRAME_HAPTIC_DURATION_MS_PROPERTY_KEY: u16 = primer_plan::KEYFRAME_HAPTIC_DURATION_MS_KEY;
const KEYFRAME_HAPTIC_INTENSITY_PROPERTY_KEY: u16 = primer_plan::KEYFRAME_HAPTIC_INTENSITY_KEY;

const STATE_MACHINE_TYPE_KEY: u16 = 53;
const STATE_MACHINE_LAYER_TYPE_KEY: u16 = 57;
const ANIMATION_STATE_TYPE_KEY: u16 = 61;
const ANY_STATE_TYPE_KEY: u16 = 62;
const ENTRY_STATE_TYPE_KEY: u16 = 63;
const EXIT_STATE_TYPE_KEY: u16 = 64;
const STATE_TRANSITION_TYPE_KEY: u16 = 65;
const ANIMATION_STATE_ANIMATION_ID_PROPERTY_KEY: u16 = 149;
const STATE_TRANSITION_STATE_TO_ID_PROPERTY_KEY: u16 = 151;
const STATE_TRANSITION_FLAGS_PROPERTY_KEY: u16 = 152;
const STATE_TRANSITION_EXIT_TIME_PROPERTY_KEY: u16 = 160;
/// `StateTransitionFlags::ENABLE_EXIT_TIME (1 << 2) | EXIT_TIME_IS_PERCENTAGE (1 << 3)`.
const TRANSITION_AT_END_FLAGS: u32 = (1 << 2) | (1 << 3);

/// Cap on cached scrub-resume definitions per native page (matching `nux-machine`'s
/// bounded parentless definition cache; `nux-runtime` rejects `Command::Drop`
/// on non-layout-box motion definitions with `BatchProblem::DropNotLayoutBox`).
const MAX_SCRUB_DEFS_PER_PAGE: usize = 64;

/// Canonical, totally-ordered representation of a [`primer_plan::Value`] inside a [`Step`].
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum ValueOrd {
    Number(u64),
    Bool(bool),
    Text(String),
    None,
    Some(Box<ValueOrd>),
    Record(Vec<ValueOrd>),
    List(Vec<ValueOrd>),
    Duration(i64),
    Moment(i64),
}

impl ValueOrd {
    fn from_value(v: &primer_plan::Value) -> Self {
        match v {
            primer_plan::Value::Number(n) => Self::Number(n.get().to_bits()),
            primer_plan::Value::Bool(b) => Self::Bool(*b),
            primer_plan::Value::Text(s) => Self::Text(s.clone()),
            primer_plan::Value::None => Self::None,
            primer_plan::Value::Some(inner) => Self::Some(Box::new(Self::from_value(inner))),
            primer_plan::Value::Record(fields) => Self::Record(fields.iter().map(Self::from_value).collect()),
            primer_plan::Value::List(items) => Self::List(items.iter().map(Self::from_value).collect()),
            primer_plan::Value::Duration(d) => Self::Duration(*d),
            primer_plan::Value::Moment(m) => Self::Moment(*m),
        }
    }
}

/// Canonical, totally-ordered representation of a [`Step`] for cache keys.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct StepOrd {
    region: u32,
    arm: Option<u32>,
    row: Option<ValueOrd>,
}

impl StepOrd {
    fn from_step(step: &Step) -> Self {
        match &step.key {
            nux_machine::Key::Arm(a) => Self {
                region: step.region.0,
                arm: Some(*a),
                row: None,
            },
            nux_machine::Key::Row(v) => Self {
                region: step.region.0,
                arm: None,
                row: Some(ValueOrd::from_value(v)),
            },
        }
    }
}

/// Cache key for a reusable scrub-resume motion definition on a native page.
///
/// Includes `engine_path` so multiple nested copies of the same component on
/// one page never collide across distinct artboards (`UNIV-8388`).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct ScrubDefKey {
    engine_path: Vec<StepOrd>,
    source: TimelineSource,
    target_kind: u8,
    target_id: u64,
    seek_frame: u32,
    reverse_half: bool,
}

impl ScrubDefKey {
    fn new(
        engine_path: &[Step],
        source: TimelineSource,
        target: TimelineTarget,
        seek_frame: u32,
        reverse_half: bool,
    ) -> Self {
        let (target_kind, target_id) = match target {
            TimelineTarget::Artboard => (0, 0),
            TimelineTarget::Element(e) => (1, u64::from(e.0)),
            TimelineTarget::Object(o) => (2, u64::from(o.0)),
            TimelineTarget::EngineObject(id) => (3, id),
        };
        Self {
            engine_path: engine_path.iter().map(StepOrd::from_step).collect(),
            source,
            target_kind,
            target_id,
            seek_frame,
            reverse_half,
        }
    }
}

/// Loop mode of a compiled `LinearAnimation`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimelineLoop {
    OneShot,
    Loop,
    PingPong,
}

impl TimelineLoop {
    fn from_raw(raw: u32) -> Self {
        match raw {
            1 => Self::Loop,
            2 => Self::PingPong,
            _ => Self::OneShot,
        }
    }
}

/// Which plan table row and part position defines a compiled `LinearAnimation`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TimelineSource {
    /// A `LinearAnimation` inside `Plan::tables().motions[motion]` at part offset `part_index`.
    Motion { motion: MotionId, part_index: u32 },
    /// A `LinearAnimation` inside `Plan::tables().follows[follow]` at part offset `part_index`.
    Follow { follow: FollowId, part_index: u32 },
    /// A `LinearAnimation` inside `Plan::tables().exit_animations` for `element` at offset `part_index`.
    Exit { element: ElementId, part_index: u32 },
}

/// Which target(s) within a presented component a lookup or seek applies to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TimelineTarget {
    /// Every element animated on the component / artboard.
    #[default]
    Artboard,
    /// Only tracks targeting `element`.
    Element(ElementId),
    /// Only tracks targeting `object` (resolving both file objects and made objects).
    Object(ObjectId),
    /// Only tracks targeting a specific live engine object ID (translated through `IdRemap`).
    EngineObject(u64),
}

/// Filter passed to [`Session::timelines_for`] and [`Session::seek_keyframes`].
///
/// Any unset field matches all candidates. By default, compiler-generated
/// auxiliary timelines (`*.wait`, `*.rest`, `still`) are excluded unless
/// `include_auxiliary` is set to `true`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TimelineQuery<'a> {
    pub component: Option<ComponentId>,
    pub target: TimelineTarget,
    pub name: Option<&'a str>,
    pub heading: Option<&'a str>,
    pub source: Option<TimelineSource>,
    pub include_auxiliary: bool,
}

impl<'a> TimelineQuery<'a> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn component(mut self, component: ComponentId) -> Self {
        self.component = Some(component);
        self
    }

    pub fn element(mut self, element: ElementId) -> Self {
        self.target = TimelineTarget::Element(element);
        self
    }

    pub fn object(mut self, object: ObjectId) -> Self {
        self.target = TimelineTarget::Object(object);
        self
    }

    pub fn engine_object(mut self, engine_id: u64) -> Self {
        self.target = TimelineTarget::EngineObject(engine_id);
        self
    }

    pub fn name(mut self, name: &'a str) -> Self {
        self.name = Some(name);
        self
    }

    pub fn heading(mut self, heading: &'a str) -> Self {
        self.heading = Some(heading);
        self
    }

    pub fn source(mut self, source: TimelineSource) -> Self {
        self.source = Some(source);
        self
    }

    pub fn include_auxiliary(mut self, include: bool) -> Self {
        self.include_auxiliary = include;
        self
    }
}

/// Metadata describing one compiled engine `LinearAnimation` timeline resolved
/// on a live presented instance.
#[derive(Clone, Debug, PartialEq)]
pub struct MotionTimelineInfo {
    pub source: TimelineSource,
    pub component: ComponentId,
    /// `None` for the presentation's root component, `Some(idx)` for a live
    /// nested `use`/`for` instance in `InstanceView::nested`.
    pub nested_index: Option<u32>,
    pub arm: Option<ArmId>,
    /// Engine timeline name stored on the `LinearAnimation` part (e.g. `"motion0"`,
    /// `"animator.0.s0"`, or a recording block's `keyframes` name).
    pub name: String,
    /// Authored `keyframes` block name when known from the plan's metadata.
    /// embedded in the timeline name.
    pub block_name: Option<String>,
    pub fps: u32,
    pub duration_frames: u32,
    pub duration_secs: f32,
    pub speed: f32,
    pub loop_mode: TimelineLoop,
    pub work_area: Option<(u32, u32)>,
    pub quantize: bool,
    pub is_live: bool,
    pub is_auxiliary: bool,
    /// Live engine command ID of the running motion/follow (`IdRemap`-translated), if live.
    pub live_motion_id: Option<u64>,
    /// Live engine object ID of the `LinearAnimation` definition (`IdRemap`-translated), if created.
    pub definition_id: Option<u64>,
    /// Distinct plan [`ElementId`]s keyed by this `LinearAnimation`.
    pub target_elements: Vec<ElementId>,
    /// Distinct live engine object IDs (`IdRemap`-translated) keyed by this `LinearAnimation`.
    pub target_engine_ids: Vec<u64>,
    /// All `(live_engine_target_id, engine_property_key)` pairs keyed by this `LinearAnimation`.
    pub keyed_properties: Vec<(u64, u16)>,
}

/// Snapshot of an active keyframes seek/hold on a presentation.
#[derive(Clone, Debug, PartialEq)]
pub struct KeyframesHoldInfo {
    pub time_secs: f32,
    pub paused: bool,
    pub paused_motions: Vec<u64>,
    pub resume_motions: Vec<u64>,
}

/// Why a timeline lookup, seek, resume, or release call could not proceed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScrubError {
    /// The presentation is not currently shown on the session's stack.
    UnknownInstance,
    /// `time_secs` is NaN or infinite.
    InvalidTime,
    /// No compiled timeline on the presentation matched the query.
    NoMatchingTimeline,
    /// The matching timeline has no live command-built target objects to scrub.
    NoLiveTargets,
    /// Command IDs on the page's surface were exhausted.
    IdsRanOut,
    /// Lowering the scrub writes into engine operations failed.
    DriverFailed,
}

impl fmt::Display for ScrubError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownInstance => f.write_str("presentation is not currently shown"),
            Self::InvalidTime => f.write_str("seek time must be finite"),
            Self::NoMatchingTimeline => f.write_str("no compiled timeline matched the query"),
            Self::NoLiveTargets => f.write_str("matching timeline has no live command-built targets"),
            Self::IdsRanOut => f.write_str("surface command IDs ran out"),
            Self::DriverFailed => f.write_str("failed to lower scrub writes into engine operations"),
        }
    }
}

impl std::error::Error for ScrubError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum PausedKind {
    Motion { nested_index: Option<u32>, motion_offset: usize },
    Follow { nested_index: Option<u32>, follow_offset: usize },
}

#[derive(Clone, Debug)]
struct PausedMotion {
    kind: PausedKind,
    engine_path: Vec<Step>,
    engine_motion_id: u64,
}

#[derive(Clone, Debug)]
struct ResumeMotion {
    engine_path: Vec<Step>,
    engine_motion_id: u64,
}

/// Internal per-presentation keyframes scrub/hold state stored on [`Session`].
#[derive(Clone, Debug, Default)]
pub(crate) struct KeyframesHold {
    pub(crate) time_secs: f32,
    pub(crate) paused: bool,
    paused_motions: Vec<PausedMotion>,
    resume_motions: Vec<ResumeMotion>,
}

impl KeyframesHold {
    pub(crate) fn info(&self) -> KeyframesHoldInfo {
        KeyframesHoldInfo {
            time_secs: self.time_secs,
            paused: self.paused,
            paused_motions: self.paused_motions.iter().map(|m| m.engine_motion_id).collect(),
            resume_motions: self.resume_motions.iter().map(|m| m.engine_motion_id).collect(),
        }
    }

    pub(crate) fn end_resume_writes(&self) -> Vec<Write> {
        self.resume_motions
            .iter()
            .map(|r| Write::End {
                at: r.engine_path.clone(),
                motion: r.engine_motion_id,
            })
            .collect()
    }

    pub(crate) fn paused_motion_ids(&self) -> CompactSet<u64> {
        self.paused_motions.iter().map(|m| m.engine_motion_id).collect()
    }
}

// ---------------------------------------------------------------------------
// Compiled LinearAnimation part parser & evaluator
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
struct CubicCurve {
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
}

#[derive(Clone, Debug)]
enum KeyValue {
    Number(f32),
    Color(u32),
    Unsigned(u32),
    Bool(bool),
    Text(String),
    Haptic { duration_ms: u32, intensity: f32 },
}

impl KeyValue {
    fn to_command_value(&self) -> CommandValue {
        match self {
            Self::Number(n) => CommandValue::Number(*n),
            Self::Color(c) => CommandValue::Color(*c),
            Self::Unsigned(u) => CommandValue::Unsigned(*u),
            Self::Bool(b) => CommandValue::Bool(*b),
            Self::Text(s) => CommandValue::Text(s.clone()),
            Self::Haptic { .. } => CommandValue::Number(0.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum KeyInterp {
    Hold,
    Linear,
    Cubic(Option<u32>),
}

#[derive(Clone, Debug)]
struct ParsedKeyFrame {
    kind: u16,
    frame: u32,
    interp: KeyInterp,
    value: KeyValue,
}

#[derive(Clone, Debug)]
struct ParsedKeyedProperty {
    property_key: u16,
    frames: Vec<ParsedKeyFrame>,
}

impl ParsedKeyedProperty {
    fn is_haptic(&self) -> bool {
        self.frames.iter().any(|f| f.kind == KEYFRAME_HAPTIC_TYPE_KEY)
    }
}

#[derive(Clone, Debug)]
struct ParsedKeyedObject {
    slot: u32,
    properties: Vec<ParsedKeyedProperty>,
}

#[derive(Clone, Debug)]
struct ParsedTimeline {
    part_pos: u32,
    name: String,
    fps: u32,
    duration: u32,
    speed: f32,
    loop_mode: TimelineLoop,
    work_start: u32,
    work_end: u32,
    enable_work_area: bool,
    quantize: bool,
    keyed_objects: Vec<ParsedKeyedObject>,
}

impl ParsedTimeline {
    fn start_frame(&self) -> u32 {
        if self.enable_work_area { self.work_start } else { 0 }
    }

    fn end_frame(&self) -> u32 {
        if self.enable_work_area { self.work_end } else { self.duration }
    }

    fn rate(&self) -> f32 {
        self.fps as f32
    }

    fn start_seconds(&self) -> f32 {
        if self.fps == 0 {
            return 0.0;
        }
        self.start_frame() as f32 / self.rate()
    }

    fn end_seconds(&self) -> f32 {
        if self.fps == 0 {
            return 0.0;
        }
        self.end_frame() as f32 / self.rate()
    }

    fn duration_secs(&self) -> f32 {
        if self.fps == 0 {
            return 0.0;
        }
        let span = self.end_frame().saturating_sub(self.start_frame());
        let raw = span as f32 / self.rate();
        let spd = self.speed.abs();
        if spd > 0.0 { raw / spd } else { raw }
    }

    fn work_area(&self) -> Option<(u32, u32)> {
        self.enable_work_area.then_some((self.work_start, self.work_end))
    }

    /// Map an elapsed playback timestamp `time_secs` into the timeline's local
    /// evaluation time (in seconds), matching `nux-runtime`'s
    /// `LinearAnimation` timing, looping, ping-pong, speed, work-area, and
    /// quantize rules.
    fn local_time_at(&self, time_secs: f32) -> f32 {
        self.local_time_and_direction_at(time_secs).0
    }

    /// Map an elapsed playback timestamp `time_secs` into `(local_secs, reverse_half)`,
    /// matching `nux-runtime`'s `LinearAnimation` timing, looping, ping-pong,
    /// speed, work-area, and quantize rules. `reverse_half` is `true` when a
    /// `PingPong` animation is in its backward pass.
    fn local_time_and_direction_at(&self, time_secs: f32) -> (f32, bool) {
        if self.fps == 0 {
            return (0.0, false);
        }
        let start = self.start_seconds();
        let end = self.end_seconds();
        let span = end - start;
        if span <= 0.0 {
            return (start, false);
        }
        let elapsed = time_secs.max(0.0);
        let raw = if self.speed >= 0.0 {
            start + elapsed * self.speed
        } else {
            end + elapsed * self.speed
        };
        let (mapped, reverse_half) = match self.loop_mode {
            TimelineLoop::OneShot => (raw.clamp(start, end), false),
            TimelineLoop::Loop => {
                let offset = (raw - start).rem_euclid(span);
                (start + offset, false)
            }
            TimelineLoop::PingPong => {
                let two_span = span * 2.0;
                let offset = (raw - start).rem_euclid(two_span);
                if self.speed >= 0.0 {
                    // Forward pass covers `[0, span)`; at the exact turnaround
                    // peak `offset == span`, playback is ready to move backward
                    // (`reverse_half = true`, `UNIV-8388`).
                    if offset < span {
                        (start + offset, false)
                    } else {
                        (end - (offset - span), true)
                    }
                } else {
                    // For negative speed, `raw` starts at `end` (`offset == span`)
                    // and moves downward through `(0, span]` in the original
                    // direction; at `offset == 0.0` (the lower turnaround) or in
                    // `(span, 2*span)`, playback reverses upward (`reverse_half = true`).
                    if offset > 0.0 && offset <= span {
                        (start + offset, false)
                    } else if offset == 0.0 {
                        (start, true)
                    } else {
                        (end - (offset - span), true)
                    }
                }
            }
        };
        if !self.quantize {
            return (mapped, reverse_half);
        }
        let rate = self.rate();
        let floored = (mapped * rate).floor();
        if !floored.is_finite() {
            return (mapped, reverse_half);
        }
        let lower = floored / rate;
        let q = if mapped < lower {
            (floored - 1.0) / rate
        } else {
            let next = (floored + 1.0) / rate;
            if mapped >= next { next } else { lower }
        };
        (q, reverse_half)
    }

    fn is_auxiliary(&self) -> bool {
        self.name == "still"
            || self.name.ends_with(".wait")
            || self.name.ends_with(".rest")
            || self.keyed_objects.is_empty()
    }
}

struct ParsedPartStream {
    interpolators: EncodedMap<u32, CubicCurve>,
    timelines: Vec<ParsedTimeline>,
    state_machine_name: Option<String>,
}

fn parse_part_stream<'a, I>(t: &Tables, parts: I) -> ParsedPartStream
where
    I: IntoIterator<Item = (u32, u16, &'a [primer_plan::ConstantRow])>,
{
    let mut interpolators: EncodedMap<u32, CubicCurve> = EncodedMap::new();
    let mut timelines: Vec<ParsedTimeline> = Vec::new();
    let mut state_machine_name: Option<String> = None;
    let mut cur_anim: Option<usize> = None;
    let mut cur_obj: Option<usize> = None;
    let mut cur_prop: Option<usize> = None;

    for (pos, kind, constants) in parts {
        match kind {
            CUBIC_EASE_INTERPOLATOR_TYPE_KEY | CUBIC_VALUE_INTERPOLATOR_TYPE_KEY => {
                let mut x1 = 0.42_f32;
                let mut y1 = 0.0_f32;
                let mut x2 = 0.58_f32;
                let mut y2 = 1.0_f32;
                for c in constants {
                    if let EngineValue::Number(n) = c.value {
                        match c.property {
                            CUBIC_X1_PROPERTY_KEY => x1 = n,
                            CUBIC_Y1_PROPERTY_KEY => y1 = n,
                            CUBIC_X2_PROPERTY_KEY => x2 = n,
                            CUBIC_Y2_PROPERTY_KEY => y2 = n,
                            _ => {}
                        }
                    }
                }
                interpolators.insert(pos, CubicCurve { x1, y1, x2, y2 });
            }
            LINEAR_ANIMATION_TYPE_KEY => {
                let mut name = String::new();
                let mut fps = 60_u32;
                let mut duration = 0_u32;
                let mut speed = 1.0_f32;
                let mut loop_val = 0_u32;
                let mut work_start = 0_u32;
                let mut work_end = 0_u32;
                let mut enable_work_area = false;
                let mut quantize = false;
                for c in constants {
                    match (c.property, &c.value) {
                        (ANIMATION_NAME_PROPERTY_KEY, EngineValue::Text(s)) => {
                            if let Some(txt) = t.string(*s) {
                                name = txt.to_owned();
                            }
                        }
                        (LINEAR_ANIMATION_FPS_PROPERTY_KEY, EngineValue::Unsigned(u)) => fps = *u,
                        (LINEAR_ANIMATION_DURATION_PROPERTY_KEY, EngineValue::Unsigned(u)) => duration = *u,
                        (LINEAR_ANIMATION_SPEED_PROPERTY_KEY, EngineValue::Number(n)) => speed = *n,
                        (LINEAR_ANIMATION_LOOP_VALUE_PROPERTY_KEY, EngineValue::Unsigned(u)) => loop_val = *u,
                        (LINEAR_ANIMATION_WORK_START_PROPERTY_KEY, EngineValue::Unsigned(u)) => work_start = *u,
                        (LINEAR_ANIMATION_WORK_END_PROPERTY_KEY, EngineValue::Unsigned(u)) => work_end = *u,
                        (LINEAR_ANIMATION_ENABLE_WORK_AREA_PROPERTY_KEY, EngineValue::Bool(b)) => enable_work_area = *b,
                        (LINEAR_ANIMATION_QUANTIZE_PROPERTY_KEY, EngineValue::Bool(b)) => quantize = *b,
                        _ => {}
                    }
                }
                let idx = timelines.len();
                timelines.push(ParsedTimeline {
                    part_pos: pos,
                    name,
                    fps,
                    duration,
                    speed,
                    loop_mode: TimelineLoop::from_raw(loop_val),
                    work_start,
                    work_end,
                    enable_work_area,
                    quantize,
                    keyed_objects: Vec::new(),
                });
                cur_anim = Some(idx);
                cur_obj = None;
                cur_prop = None;
            }
            KEYED_OBJECT_TYPE_KEY => {
                let Some(a_idx) = cur_anim else { continue };
                let Some(anim) = timelines.get_mut(a_idx) else { continue };
                let mut slot = 0_u32;
                for c in constants {
                    if c.property == KEYED_OBJECT_OBJECT_ID_PROPERTY_KEY
                        && let EngineValue::Unsigned(u) = c.value
                    {
                        slot = u;
                    }
                }
                let o_idx = anim.keyed_objects.len();
                anim.keyed_objects.push(ParsedKeyedObject {
                    slot,
                    properties: Vec::new(),
                });
                cur_obj = Some(o_idx);
                cur_prop = None;
            }
            KEYED_PROPERTY_TYPE_KEY => {
                let (Some(a_idx), Some(o_idx)) = (cur_anim, cur_obj) else { continue };
                let Some(obj) = timelines.get_mut(a_idx).and_then(|a| a.keyed_objects.get_mut(o_idx)) else {
                    continue;
                };
                let mut property_key = 0_u16;
                for c in constants {
                    if c.property == KEYED_PROPERTY_KEY_PROPERTY_KEY
                        && let EngineValue::Unsigned(u) = c.value
                        && let Ok(k) = u16::try_from(u)
                    {
                        property_key = k;
                    }
                }
                let p_idx = obj.properties.len();
                obj.properties.push(ParsedKeyedProperty {
                    property_key,
                    frames: Vec::new(),
                });
                cur_prop = Some(p_idx);
            }
            KEYFRAME_DOUBLE_TYPE_KEY
            | KEYFRAME_COLOR_TYPE_KEY
            | KEYFRAME_UINT_TYPE_KEY
            | KEYFRAME_BOOL_TYPE_KEY
            | KEYFRAME_STRING_TYPE_KEY => {
                let (Some(a_idx), Some(o_idx), Some(p_idx)) = (cur_anim, cur_obj, cur_prop) else {
                    continue;
                };
                let Some(prop) = timelines
                    .get_mut(a_idx)
                    .and_then(|a| a.keyed_objects.get_mut(o_idx))
                    .and_then(|o| o.properties.get_mut(p_idx))
                else {
                    continue;
                };
                let mut frame = 0_u32;
                let mut interp_type = 0_u32;
                let mut interp_part: Option<u32> = None;
                let mut value: Option<KeyValue> = None;
                for c in constants {
                    match (c.property, &c.value) {
                        (KEYFRAME_FRAME_PROPERTY_KEY, EngineValue::Unsigned(u)) => frame = *u,
                        (INTERPOLATING_KEYFRAME_TYPE_PROPERTY_KEY, EngineValue::Unsigned(u)) => interp_type = *u,
                        (INTERPOLATING_KEYFRAME_INTERPOLATOR_ID_PROPERTY_KEY, EngineValue::Object(p)) => interp_part = Some(*p),
                        (KEYFRAME_DOUBLE_VALUE_PROPERTY_KEY, EngineValue::Number(n)) if kind == KEYFRAME_DOUBLE_TYPE_KEY => {
                            value = Some(KeyValue::Number(*n));
                        }
                        (KEYFRAME_COLOR_VALUE_PROPERTY_KEY, EngineValue::Color(col)) if kind == KEYFRAME_COLOR_TYPE_KEY => {
                            value = Some(KeyValue::Color(*col));
                        }
                        (KEYFRAME_UINT_VALUE_PROPERTY_KEY, EngineValue::Unsigned(u)) if kind == KEYFRAME_UINT_TYPE_KEY => {
                            value = Some(KeyValue::Unsigned(*u));
                        }
                        (KEYFRAME_BOOL_VALUE_PROPERTY_KEY, EngineValue::Bool(b)) if kind == KEYFRAME_BOOL_TYPE_KEY => {
                            value = Some(KeyValue::Bool(*b));
                        }
                        (KEYFRAME_STRING_VALUE_PROPERTY_KEY, EngineValue::Text(s)) if kind == KEYFRAME_STRING_TYPE_KEY => {
                            if let Some(txt) = t.string(*s) {
                                value = Some(KeyValue::Text(txt.to_owned()));
                            }
                        }
                        _ => {}
                    }
                }
                let value = value.unwrap_or_else(|| match kind {
                    KEYFRAME_DOUBLE_TYPE_KEY => KeyValue::Number(0.0),
                    KEYFRAME_COLOR_TYPE_KEY => KeyValue::Color(0),
                    KEYFRAME_UINT_TYPE_KEY => KeyValue::Unsigned(0),
                    KEYFRAME_BOOL_TYPE_KEY => KeyValue::Bool(false),
                    _ => KeyValue::Text(String::new()),
                });
                let interp = match interp_type {
                    1 => KeyInterp::Linear,
                    2 => KeyInterp::Cubic(interp_part),
                    _ => KeyInterp::Hold,
                };
                prop.frames.push(ParsedKeyFrame {
                    kind,
                    frame,
                    interp,
                    value,
                });
            }
            KEYFRAME_CALLBACK_TYPE_KEY => {
                // Callbacks (cues) are never fired during scrub evaluation.
            }
            KEYFRAME_HAPTIC_TYPE_KEY => {
                let (Some(a_idx), Some(o_idx), Some(p_idx)) = (cur_anim, cur_obj, cur_prop) else {
                    continue;
                };
                let Some(prop) = timelines
                    .get_mut(a_idx)
                    .and_then(|a| a.keyed_objects.get_mut(o_idx))
                    .and_then(|o| o.properties.get_mut(p_idx))
                else {
                    continue;
                };
                let mut frame = 0_u32;
                let mut duration_ms = 30_u32;
                let mut intensity = 0.5_f32;
                for c in constants {
                    match (c.property, &c.value) {
                        (KEYFRAME_FRAME_PROPERTY_KEY, EngineValue::Unsigned(u)) => frame = *u,
                        (KEYFRAME_HAPTIC_DURATION_MS_PROPERTY_KEY, EngineValue::Unsigned(u)) => duration_ms = *u,
                        (KEYFRAME_HAPTIC_INTENSITY_PROPERTY_KEY, EngineValue::Number(n)) => intensity = *n,
                        _ => {}
                    }
                }
                prop.frames.push(ParsedKeyFrame {
                    kind: KEYFRAME_HAPTIC_TYPE_KEY,
                    frame,
                    interp: KeyInterp::Hold,
                    value: KeyValue::Haptic { duration_ms, intensity },
                });
            }
            STATE_MACHINE_TYPE_KEY => {
                for c in constants {
                    if c.property == ANIMATION_NAME_PROPERTY_KEY
                        && let EngineValue::Text(s) = c.value
                        && let Some(txt) = t.string(s)
                        && !txt.is_empty()
                    {
                        state_machine_name = Some(txt.to_owned());
                    }
                }
            }
            _ => {}
        }
    }

    for anim in &mut timelines {
        for obj in &mut anim.keyed_objects {
            for prop in &mut obj.properties {
                primer_plan::compact_sort::sort_by_key(&mut prop.frames, |f| f.frame);
            }
        }
    }

    ParsedPartStream {
        interpolators,
        timelines,
        state_machine_name,
    }
}

fn parse_motion_row(t: &Tables, motion_id: MotionId) -> Option<ParsedPartStream> {
    let row = t.motions.get(motion_id.index())?;
    let parts = t.motion_parts_of(motion_id)?;
    let mut items = Vec::with_capacity(parts.len());
    for (pos, part) in (0u32..).zip(parts) {
        let part_id = primer_plan::MotionPartId(row.parts.start.saturating_add(pos));
        let constants = t.motion_constants_of(part_id)?;
        items.push((pos, part.kind, constants));
    }
    Some(parse_part_stream(t, items))
}

fn parse_follow_row(t: &Tables, follow_id: FollowId) -> Option<ParsedPartStream> {
    let row = t.follows.get(follow_id.index())?;
    let parts = t.follow_parts_of(follow_id)?;
    let mut items = Vec::with_capacity(parts.len());
    for (pos, part) in (0u32..).zip(parts) {
        let part_id = primer_plan::FollowPartId(row.parts.start.saturating_add(pos));
        let constants = t.follow_constants_of(part_id)?;
        items.push((pos, part.kind, constants));
    }
    Some(parse_part_stream(t, items))
}

fn parse_exit_row(t: &Tables, exit_id: ExitAnimationId, exit: &primer_plan::ExitAnimationRow) -> Option<ParsedPartStream> {
    let objs = t.exit_objects_of(exit_id)?;
    let mut items = Vec::with_capacity(objs.len());
    for (pos, obj) in (0u32..).zip(objs) {
        let obj_row = exit.objects.start.saturating_add(pos);
        let constants = t.exit_constants_of(obj_row)?;
        items.push((pos, obj.kind, constants));
    }
    Some(parse_part_stream(t, items))
}

/// Evaluate cubic bezier `y(x)` for control points `(x1, y1, x2, y2)`,
/// matching Rive/CSS `CubicEaseInterpolator`.
fn eval_cubic_bezier(curve: CubicCurve, x: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    if (curve.x1 - curve.y1).abs() < 1e-6 && (curve.x2 - curve.y2).abs() < 1e-6 {
        return x;
    }
    let ax = 3.0 * curve.x1 - 3.0 * curve.x2 + 1.0;
    let bx = 3.0 * curve.x2 - 6.0 * curve.x1;
    let cx = 3.0 * curve.x1;

    let sample_x = |u: f32| ((ax * u + bx) * u + cx) * u;
    let sample_dx = |u: f32| (3.0 * ax * u + 2.0 * bx) * u + cx;

    // Newton-Raphson first.
    let mut u = x;
    let mut solved = false;
    for _ in 0..8 {
        let err = sample_x(u) - x;
        if err.abs() < 1e-6 {
            solved = true;
            break;
        }
        let dx = sample_dx(u);
        if dx.abs() < 1e-6 {
            break;
        }
        u = (u - err / dx).clamp(0.0, 1.0);
    }

    // Binary subdivision fallback.
    if !solved {
        let mut lo = 0.0_f32;
        let mut hi = 1.0_f32;
        u = x;
        for _ in 0..24 {
            let cur = sample_x(u);
            if (cur - x).abs() < 1e-6 {
                break;
            }
            if x > cur {
                lo = u;
            } else {
                hi = u;
            }
            u = 0.5 * (lo + hi);
        }
    }

    let ay = 3.0 * curve.y1 - 3.0 * curve.y2 + 1.0;
    let by = 3.0 * curve.y2 - 6.0 * curve.y1;
    let cy = 3.0 * curve.y1;
    ((ay * u + by) * u + cy) * u
}

/// ARGB channel-wise interpolation matching `nux-runtime`'s `color_lerp`.
fn lerp_argb(from: u32, to: u32, mix: f32) -> u32 {
    let lerp_ch = |a: u32, b: u32| -> u32 {
        let af = a as f32;
        let bf = b as f32;
        let v = af + (bf - af) * mix;
        v.clamp(0.0, 255.0).round() as u32
    };
    let a = lerp_ch((from >> 24) & 0xFF, (to >> 24) & 0xFF);
    let r = lerp_ch((from >> 16) & 0xFF, (to >> 16) & 0xFF);
    let g = lerp_ch((from >> 8) & 0xFF, (to >> 8) & 0xFF);
    let b = lerp_ch(from & 0xFF, to & 0xFF);
    (a << 24) | (r << 16) | (g << 8) | b
}

/// Evaluate one [`ParsedKeyedProperty`] at local timeline time `eval_secs`.
fn evaluate_property(
    prop: &ParsedKeyedProperty,
    fps: u32,
    eval_secs: f32,
    interpolators: &EncodedMap<u32, CubicCurve>,
) -> Option<CommandValue> {
    if prop.is_haptic() {
        return None;
    }
    let first = prop.frames.first()?;
    let last = prop.frames.last()?;
    if fps == 0 || prop.frames.len() == 1 {
        return Some(first.value.to_command_value());
    }
    let rate = fps as f32;
    let first_t = first.frame as f32 / rate;
    if eval_secs <= first_t {
        return Some(first.value.to_command_value());
    }
    let last_t = last.frame as f32 / rate;
    if eval_secs >= last_t {
        return Some(last.value.to_command_value());
    }

    // Find pair (kf_a, kf_b) where t_a <= eval_secs < t_b.
    let mut prev = first;
    for next in prop.frames.iter().skip(1) {
        let t_next = next.frame as f32 / rate;
        if eval_secs < t_next {
            let t_prev = prev.frame as f32 / rate;
            let span = t_next - t_prev;
            if span <= 0.0 {
                return Some(prev.value.to_command_value());
            }
            let raw_factor = ((eval_secs - t_prev) / span).clamp(0.0, 1.0);
            let mix = match prev.interp {
                KeyInterp::Hold => return Some(prev.value.to_command_value()),
                KeyInterp::Linear => raw_factor,
                KeyInterp::Cubic(part_opt) => match part_opt.and_then(|p| interpolators.get(&p).copied()) {
                    Some(curve) => eval_cubic_bezier(curve, raw_factor),
                    None => raw_factor,
                },
            };
            return Some(match (&prev.value, &next.value) {
                (KeyValue::Number(a), KeyValue::Number(b)) => CommandValue::Number(a + (b - a) * mix),
                (KeyValue::Color(a), KeyValue::Color(b)) => CommandValue::Color(lerp_argb(*a, *b, mix)),
                _ => prev.value.to_command_value(),
            });
        }
        prev = next;
    }
    Some(last.value.to_command_value())
}

// ---------------------------------------------------------------------------
// Resolution helpers on live Session state
// ---------------------------------------------------------------------------

fn resolve_made_machine_id(plan: &Plan, state: &ComponentView, element: ElementId, position: u32) -> Option<u64> {
    if let Some(before) = plan.instance_place(element) {
        return state.made_with?.checked_add(before)?.checked_add(u64::from(position));
    }
    let (arm_id, before) = plan.element_place(element)?;
    let t = plan.tables();
    let row = t.elements.get(element.index())?;
    let regions = t.regions_of(row.component)?;
    for (k, region) in regions.iter().enumerate() {
        let Some(arm_pos) = state.showing.get(k).copied().flatten() else { continue };
        if matches!(region.kind, primer_plan::RegionKind::For | primer_plan::RegionKind::Children) {
            continue;
        }
        if region.arms.nth(arm_pos) == Some(arm_id)
            && let Some(base) = state.made.get(k).copied().flatten()
        {
            return base.checked_add(before)?.checked_add(u64::from(position));
        }
    }
    None
}

fn live_nodes_of<'a>(
    plan: &Plan,
    root_comp: ComponentId,
    iv: &'a InstanceView,
) -> Vec<(Option<u32>, ComponentId, &'a ComponentView)> {
    let mut nodes = Vec::new();
    if let Some(root_state) = iv.state.as_ref() {
        nodes.push((None, root_comp, root_state));
    }
    for (idx, nested) in iv.nested.iter().enumerate() {
        let Ok(idx_u32) = u32::try_from(idx) else { continue };
        if let Some(comp) = nested_component_in(plan, &iv.nested, idx) {
            nodes.push((Some(idx_u32), comp, &nested.state));
        }
    }
    nodes
}

fn matches_name_and_heading(
    timeline_name: &str,
    block_name: Option<&str>,
    query_name: Option<&str>,
    query_heading: Option<&str>,
) -> bool {
    match (query_name, query_heading) {
        (None, None) => true,
        (Some(want), None) => {
            timeline_name == want
                || block_name == Some(want)
                || timeline_name
                    .strip_prefix(want)
                    .is_some_and(|rest| rest.starts_with('/') || rest.starts_with('.'))
        }
        (None, Some(heading)) => {
            timeline_name == heading
                || timeline_name
                    .strip_suffix(heading)
                    .is_some_and(|prefix| prefix.ends_with('/') || prefix.ends_with('.'))
        }
        (Some(want), Some(heading)) => {
            let slash_form = format!("{want}/{heading}");
            let dot_form = format!("{want}.{heading}");
            timeline_name == slash_form
                || timeline_name == dot_form
                || (block_name == Some(want)
                    && (timeline_name == heading
                        || timeline_name
                            .strip_suffix(heading)
                            .is_some_and(|prefix| prefix.ends_with('/') || prefix.ends_with('.'))))
        }
    }
}

fn block_name_from_timeline(name: &str) -> Option<String> {
    if let Some((block, _)) = name.split_once('/') {
        Some(block.to_owned())
    } else if !name.is_empty()
        && !name.starts_with("motion")
        && !name.starts_with("animator.")
        && name != "still"
    {
        Some(name.to_owned())
    } else {
        None
    }
}

fn resolved_block_name(timeline_name: &str, is_aux: bool, sm_name: Option<&str>) -> Option<String> {
    block_name_from_timeline(timeline_name).or_else(|| {
        (!is_aux && timeline_name.starts_with("motion"))
            .then_some(sm_name)
            .flatten()
            .filter(|n| !n.is_empty() && *n != "machine" && !n.starts_with("animator.") && !n.ends_with("::animator"))
            .map(str::to_owned)
    })
}

#[derive(Clone, Debug)]
struct ResolvedTargetSlot {
    element: Option<ElementId>,
    file_object: Option<ObjectId>,
    engine_id: Option<u64>,
}

fn slot_matches_target(
    plan: &Plan,
    component: ComponentId,
    slot: &ResolvedTargetSlot,
    target: TimelineTarget,
) -> bool {
    match target {
        TimelineTarget::Artboard => true,
        TimelineTarget::Element(want_el) => slot.element == Some(want_el),
        TimelineTarget::Object(want_obj) => {
            if slot.file_object == Some(want_obj) {
                return true;
            }
            if let Some((el, _pos)) = plan.made_object(component, want_obj) {
                return slot.element == Some(el);
            }
            false
        }
        TimelineTarget::EngineObject(want_id) => slot.engine_id == Some(want_id),
    }
}

struct MatchedTimeline {
    info: MotionTimelineInfo,
    parsed: ParsedTimeline,
    interpolators: EncodedMap<u32, CubicCurve>,
    engine_path: Vec<Step>,
    slots: Vec<ResolvedTargetSlot>,
    live_motion_ref: Option<(PausedKind, u64)>,
}

fn collect_matched_timelines(
    session: &Session,
    presentation: Presentation,
    query: &TimelineQuery<'_>,
) -> Result<(u64, Vec<MatchedTimeline>), ScrubError> {
    if !session.current(presentation) {
        return Err(ScrubError::UnknownInstance);
    }
    let inst = Instance(presentation.instance);
    let stack = on_stack(session.device.alive.copy.as_ref());
    let root_comp = stack
        .iter()
        .find(|one| one.instance == inst)
        .and_then(|one| one.component(session.plan.tables()))
        .ok_or(ScrubError::UnknownInstance)?;
    let iv = session
        .device
        .alive
        .view
        .of(inst)
        .ok_or(ScrubError::UnknownInstance)?;

    let plan = &session.plan;
    let t = plan.tables();
    let bottom = session.page_bottom_for(presentation.instance);
    let nodes = live_nodes_of(plan, root_comp, iv);
    let mut out = Vec::new();

    for (nested_index, comp, state) in nodes {
        if let Some(want_comp) = query.component
            && want_comp != comp
        {
            continue;
        }
        let ep = engine_path_in(plan, &iv.nested, nested_index);

        // 1. Command-route `MotionRow`s.
        let first_motion = t.motions.partition_point(|row| row.component < comp);
        let motions = t.motions_of(comp);
        for (offset, motion_row) in motions.iter().enumerate() {
            let Ok(motion_u32) = u32::try_from(first_motion.saturating_add(offset)) else {
                continue;
            };
            let motion_id = MotionId(motion_u32);
            let Some(stream) = parse_motion_row(t, motion_id) else { continue };
            let target_rows = t.motion_targets_of(motion_id).unwrap_or(&[]);
            let live_motion = state.live_motions.get(offset).and_then(|m| m.as_ref());
            let def_base_machine = live_motion.map(|lm| lm.def_base);
            let live_motion_engine_id = live_motion.map(|lm| session.to_engine_id(presentation.instance, lm.motion));

            let mut resolved_slots = Vec::with_capacity(target_rows.len());
            for (slot_idx, tr) in (0u32..).zip(target_rows) {
                match tr.target {
                    MotionTarget::Made { element, position } => {
                        let machine_id = live_motion
                            .and_then(|lm| lm.targets.get(slot_idx as usize).copied().flatten())
                            .and_then(|r| match r {
                                ObjectRef::Id(id) => Some(id),
                                ObjectRef::File(_) => None,
                            })
                            .or_else(|| resolve_made_machine_id(plan, state, element, position));
                        let engine_id = machine_id.map(|id| session.to_engine_id(presentation.instance, id));
                        resolved_slots.push(ResolvedTargetSlot {
                            element: Some(element),
                            file_object: None,
                            engine_id,
                        });
                    }
                    MotionTarget::File(obj) => {
                        resolved_slots.push(ResolvedTargetSlot {
                            element: None,
                            file_object: Some(obj),
                            engine_id: None,
                        });
                    }
                    MotionTarget::Part(_) => {
                        resolved_slots.push(ResolvedTargetSlot {
                            element: None,
                            file_object: None,
                            engine_id: None,
                        });
                    }
                }
            }

            for parsed in stream.timelines {
                let source = TimelineSource::Motion {
                    motion: motion_id,
                    part_index: parsed.part_pos,
                };
                if let Some(want_src) = query.source
                    && want_src != source
                {
                    continue;
                }
                let is_aux = parsed.is_auxiliary();
                if is_aux && !query.include_auxiliary && query.source != Some(source) {
                    continue;
                }
                let block_name = resolved_block_name(&parsed.name, is_aux, stream.state_machine_name.as_deref());
                if !matches_name_and_heading(&parsed.name, block_name.as_deref(), query.name, query.heading) {
                    continue;
                }

                // Collect slots referenced by this timeline's `KeyedObject`s.
                let mut target_elements = Vec::new();
                let mut target_engine_ids = Vec::new();
                let mut keyed_properties = Vec::new();
                let mut any_slot_matched = false;
                for ko in &parsed.keyed_objects {
                    let Some(slot_info) = resolved_slots.get(ko.slot as usize) else { continue };
                    if slot_matches_target(plan, comp, slot_info, query.target) {
                        any_slot_matched = true;
                        if let Some(el) = slot_info.element
                            && !target_elements.contains(&el)
                        {
                            target_elements.push(el);
                        }
                        if let Some(eid) = slot_info.engine_id {
                            if !target_engine_ids.contains(&eid) {
                                target_engine_ids.push(eid);
                            }
                            for kp in &ko.properties {
                                if !kp.frames.is_empty() {
                                    keyed_properties.push((eid, kp.property_key));
                                }
                            }
                        }
                    }
                }
                if query.target != TimelineTarget::Artboard && !any_slot_matched {
                    continue;
                }

                let definition_id = def_base_machine
                    .and_then(|b| b.checked_add(u64::from(parsed.part_pos)))
                    .map(|id| session.to_engine_id(presentation.instance, id));
                let info = MotionTimelineInfo {
                    source,
                    component: comp,
                    nested_index,
                    arm: motion_row.arm,
                    name: parsed.name.clone(),
                    block_name: block_name.clone(),
                    fps: parsed.fps,
                    duration_frames: parsed.duration,
                    duration_secs: parsed.duration_secs(),
                    speed: parsed.speed,
                    loop_mode: parsed.loop_mode,
                    work_area: parsed.work_area(),
                    quantize: parsed.quantize,
                    is_live: live_motion.is_some(),
                    is_auxiliary: is_aux,
                    live_motion_id: live_motion_engine_id,
                    definition_id,
                    target_elements,
                    target_engine_ids,
                    keyed_properties,
                };
                out.push(MatchedTimeline {
                    info,
                    parsed,
                    interpolators: stream.interpolators.clone(),
                    engine_path: ep.clone(),
                    slots: resolved_slots.clone(),
                    live_motion_ref: live_motion_engine_id.map(|eid| {
                        (
                            PausedKind::Motion {
                                nested_index,
                                motion_offset: offset,
                            },
                            eid,
                        )
                    }),
                });
            }
        }

        // 2. Command-route `FollowRow`s (scroll / drag driven keyframes).
        let first_follow = t.follows.partition_point(|row| row.component < comp);
        let follows = t.follows_of(comp);
        for (offset, follow_row) in follows.iter().enumerate() {
            let Ok(follow_u32) = u32::try_from(first_follow.saturating_add(offset)) else {
                continue;
            };
            let follow_id = FollowId(follow_u32);
            let Some(stream) = parse_follow_row(t, follow_id) else { continue };
            let target_rows = t.follow_targets_of(follow_id).unwrap_or(&[]);
            let live_follow = state.follow_motions.get(offset).and_then(|f| *f);
            let def_base_machine = state
                .follow_defs
                .iter()
                .find(|(fid, _)| *fid == follow_id)
                .map(|(_, base)| *base)
                .or_else(|| {
                    iv.state
                        .as_ref()
                        .and_then(|root_st| root_st.follow_defs.iter().find(|(fid, _)| *fid == follow_id).map(|(_, base)| *base))
                });
            let live_follow_engine_id = live_follow.map(|(mid, _)| session.to_engine_id(presentation.instance, mid));

            let mut resolved_slots = Vec::with_capacity(target_rows.len());
            for tr in target_rows {
                match tr.target {
                    FollowRef::Made { element, position } => {
                        let machine_id = resolve_made_machine_id(plan, state, element, position);
                        let engine_id = machine_id.map(|id| session.to_engine_id(presentation.instance, id));
                        resolved_slots.push(ResolvedTargetSlot {
                            element: Some(element),
                            file_object: None,
                            engine_id,
                        });
                    }
                    FollowRef::File(obj) => {
                        resolved_slots.push(ResolvedTargetSlot {
                            element: None,
                            file_object: Some(obj),
                            engine_id: None,
                        });
                    }
                    FollowRef::Presentation => {
                        resolved_slots.push(ResolvedTargetSlot {
                            element: None,
                            file_object: None,
                            engine_id: None,
                        });
                    }
                }
            }

            for parsed in stream.timelines {
                let source = TimelineSource::Follow {
                    follow: follow_id,
                    part_index: parsed.part_pos,
                };
                if let Some(want_src) = query.source
                    && want_src != source
                {
                    continue;
                }
                let is_aux = parsed.is_auxiliary();
                if is_aux && !query.include_auxiliary && query.source != Some(source) {
                    continue;
                }
                let block_name = resolved_block_name(&parsed.name, is_aux, stream.state_machine_name.as_deref());
                if !matches_name_and_heading(&parsed.name, block_name.as_deref(), query.name, query.heading) {
                    continue;
                }

                let mut target_elements = Vec::new();
                let mut target_engine_ids = Vec::new();
                let mut keyed_properties = Vec::new();
                let mut any_slot_matched = false;
                for ko in &parsed.keyed_objects {
                    let Some(slot_info) = resolved_slots.get(ko.slot as usize) else { continue };
                    if slot_matches_target(plan, comp, slot_info, query.target) {
                        any_slot_matched = true;
                        if let Some(el) = slot_info.element
                            && !target_elements.contains(&el)
                        {
                            target_elements.push(el);
                        }
                        if let Some(eid) = slot_info.engine_id {
                            if !target_engine_ids.contains(&eid) {
                                target_engine_ids.push(eid);
                            }
                            for kp in &ko.properties {
                                if !kp.frames.is_empty() {
                                    keyed_properties.push((eid, kp.property_key));
                                }
                            }
                        }
                    }
                }
                if query.target != TimelineTarget::Artboard && !any_slot_matched {
                    continue;
                }

                let definition_id = def_base_machine
                    .and_then(|b| b.checked_add(u64::from(parsed.part_pos)))
                    .map(|id| session.to_engine_id(presentation.instance, id));
                let info = MotionTimelineInfo {
                    source,
                    component: comp,
                    nested_index,
                    arm: follow_row.arm,
                    name: parsed.name.clone(),
                    block_name: block_name.clone(),
                    fps: parsed.fps,
                    duration_frames: parsed.duration,
                    duration_secs: parsed.duration_secs(),
                    speed: parsed.speed,
                    loop_mode: parsed.loop_mode,
                    work_area: parsed.work_area(),
                    quantize: parsed.quantize,
                    is_live: live_follow.is_some(),
                    is_auxiliary: is_aux,
                    live_motion_id: live_follow_engine_id,
                    definition_id,
                    target_elements,
                    target_engine_ids,
                    keyed_properties,
                };
                out.push(MatchedTimeline {
                    info,
                    parsed,
                    interpolators: stream.interpolators.clone(),
                    engine_path: ep.clone(),
                    slots: resolved_slots.clone(),
                    live_motion_ref: live_follow_engine_id.map(|eid| {
                        (
                            PausedKind::Follow {
                                nested_index,
                                follow_offset: offset,
                            },
                            eid,
                        )
                    }),
                });
            }
        }

        // 3. `ExitAnimationRow`s owned by elements of `comp`.
        for (exit_idx, exit_row) in t.exit_animations.iter().enumerate() {
            let Ok(exit_u32) = u32::try_from(exit_idx) else { continue };
            let exit_id = ExitAnimationId(exit_u32);
            if t.elements.get(exit_row.element.index()).map(|e| e.component) != Some(comp) {
                continue;
            }
            let Some(stream) = parse_exit_row(t, exit_id, exit_row) else { continue };
            let target_rows = t.exit_targets_of(exit_id).unwrap_or(&[]);
            let mut resolved_slots = Vec::with_capacity(target_rows.len());
            for tr in target_rows {
                let machine_id = resolve_made_machine_id(plan, state, tr.element, tr.position);
                let engine_id = machine_id.map(|id| session.to_engine_id(presentation.instance, id));
                resolved_slots.push(ResolvedTargetSlot {
                    element: Some(tr.element),
                    file_object: None,
                    engine_id,
                });
            }

            for parsed in stream.timelines {
                let source = TimelineSource::Exit {
                    element: exit_row.element,
                    part_index: parsed.part_pos,
                };
                if let Some(want_src) = query.source
                    && want_src != source
                {
                    continue;
                }
                let is_aux = parsed.is_auxiliary();
                if is_aux && !query.include_auxiliary && query.source != Some(source) {
                    continue;
                }
                let block_name = resolved_block_name(&parsed.name, is_aux, stream.state_machine_name.as_deref());
                if !matches_name_and_heading(&parsed.name, block_name.as_deref(), query.name, query.heading) {
                    continue;
                }
                let mut target_elements = Vec::new();
                let mut target_engine_ids = Vec::new();
                let mut keyed_properties = Vec::new();
                let mut any_slot_matched = false;
                for ko in &parsed.keyed_objects {
                    let Some(slot_info) = resolved_slots.get(ko.slot as usize) else { continue };
                    if slot_matches_target(plan, comp, slot_info, query.target) {
                        any_slot_matched = true;
                        if let Some(el) = slot_info.element
                            && !target_elements.contains(&el)
                        {
                            target_elements.push(el);
                        }
                        if let Some(eid) = slot_info.engine_id {
                            if !target_engine_ids.contains(&eid) {
                                target_engine_ids.push(eid);
                            }
                            for kp in &ko.properties {
                                if !kp.frames.is_empty() {
                                    keyed_properties.push((eid, kp.property_key));
                                }
                            }
                        }
                    }
                }
                if query.target != TimelineTarget::Artboard && !any_slot_matched {
                    continue;
                }

                let def_base = state
                    .exit_defs
                    .iter()
                    .find(|(eid, _)| *eid == exit_id)
                    .map(|(_, base)| *base)
                    .or_else(|| {
                        iv.state
                            .as_ref()
                            .and_then(|root_st| root_st.exit_defs.iter().find(|(eid, _)| *eid == exit_id).map(|(_, base)| *base))
                    });
                let definition_id = def_base
                    .and_then(|b| b.checked_add(u64::from(parsed.part_pos)))
                    .map(|id| session.to_engine_id(presentation.instance, id));
                let info = MotionTimelineInfo {
                    source,
                    component: comp,
                    nested_index,
                    arm: None,
                    name: parsed.name.clone(),
                    block_name: block_name.clone(),
                    fps: parsed.fps,
                    duration_frames: parsed.duration,
                    duration_secs: parsed.duration_secs(),
                    speed: parsed.speed,
                    loop_mode: parsed.loop_mode,
                    work_area: parsed.work_area(),
                    quantize: parsed.quantize,
                    is_live: false,
                    is_auxiliary: is_aux,
                    live_motion_id: None,
                    definition_id,
                    target_elements,
                    target_engine_ids,
                    keyed_properties,
                };
                out.push(MatchedTimeline {
                    info,
                    parsed,
                    interpolators: stream.interpolators.clone(),
                    engine_path: ep.clone(),
                    slots: resolved_slots.clone(),
                    live_motion_ref: None,
                });
            }
        }
    }

    Ok((bottom, out))
}

/// Evaluate scrubbed `Write::SetId` writes — and, when `!paused`, emit resume
/// playback `Write::Create`/`Write::SetId`/`Write::Play` writes using the exact
/// same helper as primary (`UNIV-8393`) — directly on a peer display's `InstanceView`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn evaluate_and_resume_peer_scrub(
    plan: &Plan,
    root_comp: ComponentId,
    iv: &InstanceView,
    query: &TimelineQuery<'_>,
    time_secs: f32,
    paused: bool,
    page_cache: Option<&SortedVecMap<ScrubDefKey, u64>>,
    mut alloc_ids: impl FnMut(u64) -> Option<u64>,
) -> Result<(Vec<Write>, Vec<(Vec<Step>, u64)>, Vec<(ScrubDefKey, u64)>), ScrubError> {
    let t = plan.tables();
    let nodes = live_nodes_of(plan, root_comp, iv);
    let mut matched_list: Vec<MatchedTimeline> = Vec::new();
    for (nested_index, comp, state) in nodes {
        if let Some(want_comp) = query.component
            && want_comp != comp
        {
            continue;
        }
        let ep = engine_path_in(plan, &iv.nested, nested_index);
        let first_motion = t.motions.partition_point(|row| row.component < comp);
        for (offset, motion_row) in t.motions_of(comp).iter().enumerate() {
            let Ok(motion_u32) = u32::try_from(first_motion.saturating_add(offset)) else {
                continue;
            };
            let motion_id = MotionId(motion_u32);
            let Some(stream) = parse_motion_row(t, motion_id) else { continue };
            let target_rows = t.motion_targets_of(motion_id).unwrap_or(&[]);
            let live_motion = state.live_motions.get(offset).and_then(|m| m.as_ref());
            let mut resolved_slots = Vec::with_capacity(target_rows.len());
            for (slot_idx, tr) in (0u32..).zip(target_rows) {
                match tr.target {
                    MotionTarget::Made { element, position } => {
                        let id = live_motion
                            .and_then(|lm| lm.targets.get(slot_idx as usize).copied().flatten())
                            .and_then(|r| match r {
                                ObjectRef::Id(id) => Some(id),
                                ObjectRef::File(_) => None,
                            })
                            .or_else(|| resolve_made_machine_id(plan, state, element, position));
                        resolved_slots.push(ResolvedTargetSlot {
                            element: Some(element),
                            file_object: None,
                            engine_id: id,
                        });
                    }
                    MotionTarget::File(obj) => {
                        resolved_slots.push(ResolvedTargetSlot {
                            element: None,
                            file_object: Some(obj),
                            engine_id: None,
                        });
                    }
                    MotionTarget::Part(_) => {
                        resolved_slots.push(ResolvedTargetSlot {
                            element: None,
                            file_object: None,
                            engine_id: None,
                        });
                    }
                }
            }
            for parsed in stream.timelines {
                let source = TimelineSource::Motion {
                    motion: motion_id,
                    part_index: parsed.part_pos,
                };
                if let Some(want_src) = query.source
                    && want_src != source
                {
                    continue;
                }
                let is_aux = parsed.is_auxiliary();
                if is_aux && !query.include_auxiliary && query.source != Some(source) {
                    continue;
                }
                let block_name = resolved_block_name(&parsed.name, is_aux, stream.state_machine_name.as_deref());
                if !matches_name_and_heading(&parsed.name, block_name.as_deref(), query.name, query.heading) {
                    continue;
                }
                let mut target_elements: Vec<ElementId> = Vec::new();
                let mut target_engine_ids: Vec<u64> = Vec::new();
                let mut matches_target = false;
                for ko in &parsed.keyed_objects {
                    let Some(slot_info) = resolved_slots.get(ko.slot as usize) else { continue };
                    if slot_matches_target(plan, comp, slot_info, query.target) {
                        matches_target = true;
                        if let Some(el) = slot_info.element
                            && !target_elements.contains(&el)
                        {
                            target_elements.push(el);
                        }
                        if let Some(eid) = slot_info.engine_id
                            && !target_engine_ids.contains(&eid)
                        {
                            target_engine_ids.push(eid);
                        }
                    }
                }
                if !matches_target {
                    continue;
                }
                let is_aux = parsed.is_auxiliary();
                let definition_id = live_motion
                    .filter(|_| parsed.part_pos == motion_row.definition)
                    .and_then(|lm| lm.def_base.checked_add(u64::from(parsed.part_pos)));
                let info = MotionTimelineInfo {
                    source,
                    component: comp,
                    nested_index,
                    arm: motion_row.arm,
                    name: parsed.name.clone(),
                    block_name,
                    fps: parsed.fps,
                    duration_frames: parsed.duration,
                    duration_secs: parsed.duration_secs(),
                    speed: parsed.speed,
                    loop_mode: parsed.loop_mode,
                    work_area: parsed.work_area(),
                    quantize: parsed.quantize,
                    is_live: live_motion.is_some(),
                    is_auxiliary: is_aux,
                    live_motion_id: live_motion.map(|lm| lm.motion),
                    definition_id,
                    target_elements,
                    target_engine_ids,
                    keyed_properties: Vec::new(),
                };
                matched_list.push(MatchedTimeline {
                    info,
                    parsed,
                    interpolators: stream.interpolators.clone(),
                    engine_path: ep.clone(),
                    slots: resolved_slots.clone(),
                    live_motion_ref: None,
                });
            }
        }
    }

    let mut writes = Vec::new();
    let mut eval_times: Vec<(f32, bool)> = Vec::with_capacity(matched_list.len());
    for item in &matched_list {
        let (local_t, reverse_half) = item.parsed.local_time_and_direction_at(time_secs);
        eval_times.push((local_t, reverse_half));
        for ko in &item.parsed.keyed_objects {
            let Some(slot_info) = item.slots.get(ko.slot as usize) else { continue };
            if !slot_matches_target(plan, item.info.component, slot_info, query.target) {
                continue;
            }
            let Some(engine_id) = slot_info.engine_id else { continue };
            for kp in &ko.properties {
                if let Some(val) = evaluate_property(kp, item.parsed.fps, local_t, &item.interpolators) {
                    writes.push(Write::SetId {
                        at: item.engine_path.clone(),
                        id: engine_id,
                        property: kp.property_key,
                        value: val,
                    });
                }
            }
        }
    }

    let mut resumed_motions: Vec<(Vec<Step>, u64)> = Vec::new();
    let mut newly_cached_defs: Vec<(ScrubDefKey, u64)> = Vec::new();
    if !paused {
        let mut working_cache: SortedVecMap<ScrubDefKey, u64> = page_cache.cloned().unwrap_or_default();
        for (item, &(local_t, reverse_half)) in matched_list.iter().zip(eval_times.iter()) {
            if let Some((resumed, cached)) = emit_resume_playback_with_alloc(
                plan,
                item,
                query.target,
                local_t,
                reverse_half,
                Some(&working_cache),
                &mut alloc_ids,
                &mut writes,
            )? {
                resumed_motions.push((resumed.engine_path, resumed.engine_motion_id));
                if let Some((k, def_id)) = cached {
                    working_cache.insert(k.clone(), def_id);
                    newly_cached_defs.push((k, def_id));
                }
            }
        }
    }

    Ok((writes, resumed_motions, newly_cached_defs))
}

/// Public lookup implementation for [`Session::timelines_for`].
pub(crate) fn timelines_for(
    session: &Session,
    presentation: Presentation,
    query: &TimelineQuery<'_>,
) -> Result<Vec<MotionTimelineInfo>, ScrubError> {
    let (_bottom, matched) = collect_matched_timelines(session, presentation, query)?;
    Ok(matched.into_iter().map(|m| m.info).collect())
}

#[allow(clippy::too_many_arguments)]
fn emit_linear_animation_parts(
    at: &[Step],
    parsed: &ParsedTimeline,
    active_keyed: &[(&ParsedKeyedObject, u32)],
    interp_ids: &EncodedMap<u32, u64>,
    speed: f32,
    loop_raw: u32,
    work_area: Option<(u32, u32)>,
    next_id: &mut impl FnMut() -> Result<u64, ScrubError>,
    creates: &mut Vec<Write>,
    sets: &mut Vec<Write>,
) -> Result<u64, ScrubError> {
    let anim_id = next_id()?;
    creates.push(Write::Create {
        at: at.to_vec(),
        id: anim_id,
        kind: LINEAR_ANIMATION_TYPE_KEY,
        parent: None,
        after: None,
    });
    sets.push(Write::SetId {
        at: at.to_vec(),
        id: anim_id,
        property: LINEAR_ANIMATION_FPS_PROPERTY_KEY,
        value: CommandValue::Unsigned(parsed.fps),
    });
    sets.push(Write::SetId {
        at: at.to_vec(),
        id: anim_id,
        property: LINEAR_ANIMATION_DURATION_PROPERTY_KEY,
        value: CommandValue::Unsigned(parsed.duration),
    });
    sets.push(Write::SetId {
        at: at.to_vec(),
        id: anim_id,
        property: LINEAR_ANIMATION_SPEED_PROPERTY_KEY,
        value: CommandValue::Number(speed),
    });
    sets.push(Write::SetId {
        at: at.to_vec(),
        id: anim_id,
        property: LINEAR_ANIMATION_LOOP_VALUE_PROPERTY_KEY,
        value: CommandValue::Unsigned(loop_raw),
    });
    if let Some((ws, we)) = work_area {
        sets.push(Write::SetId {
            at: at.to_vec(),
            id: anim_id,
            property: LINEAR_ANIMATION_ENABLE_WORK_AREA_PROPERTY_KEY,
            value: CommandValue::Bool(true),
        });
        sets.push(Write::SetId {
            at: at.to_vec(),
            id: anim_id,
            property: LINEAR_ANIMATION_WORK_START_PROPERTY_KEY,
            value: CommandValue::Unsigned(ws),
        });
        sets.push(Write::SetId {
            at: at.to_vec(),
            id: anim_id,
            property: LINEAR_ANIMATION_WORK_END_PROPERTY_KEY,
            value: CommandValue::Unsigned(we),
        });
    }
    if parsed.quantize {
        sets.push(Write::SetId {
            at: at.to_vec(),
            id: anim_id,
            property: LINEAR_ANIMATION_QUANTIZE_PROPERTY_KEY,
            value: CommandValue::Bool(true),
        });
    }
    for (ko, new_slot) in active_keyed {
        let ko_id = next_id()?;
        creates.push(Write::Create {
            at: at.to_vec(),
            id: ko_id,
            kind: KEYED_OBJECT_TYPE_KEY,
            parent: None,
            after: None,
        });
        sets.push(Write::SetId {
            at: at.to_vec(),
            id: ko_id,
            property: KEYED_OBJECT_OBJECT_ID_PROPERTY_KEY,
            value: CommandValue::Unsigned(*new_slot),
        });
        for kp in &ko.properties {
            if kp.frames.is_empty() {
                continue;
            }
            let kp_id = next_id()?;
            creates.push(Write::Create {
                at: at.to_vec(),
                id: kp_id,
                kind: KEYED_PROPERTY_TYPE_KEY,
                parent: None,
                after: None,
            });
            sets.push(Write::SetId {
                at: at.to_vec(),
                id: kp_id,
                property: KEYED_PROPERTY_KEY_PROPERTY_KEY,
                value: CommandValue::Unsigned(u32::from(kp.property_key)),
            });
            for kf in &kp.frames {
                let kf_id = next_id()?;
                creates.push(Write::Create {
                    at: at.to_vec(),
                    id: kf_id,
                    kind: kf.kind,
                    parent: None,
                    after: None,
                });
                sets.push(Write::SetId {
                    at: at.to_vec(),
                    id: kf_id,
                    property: KEYFRAME_FRAME_PROPERTY_KEY,
                    value: CommandValue::Unsigned(kf.frame),
                });
                if kf.kind == KEYFRAME_HAPTIC_TYPE_KEY {
                    if let KeyValue::Haptic { duration_ms, intensity } = &kf.value {
                        sets.push(Write::SetId {
                            at: at.to_vec(),
                            id: kf_id,
                            property: KEYFRAME_HAPTIC_DURATION_MS_PROPERTY_KEY,
                            value: CommandValue::Unsigned(*duration_ms),
                        });
                        sets.push(Write::SetId {
                            at: at.to_vec(),
                            id: kf_id,
                            property: KEYFRAME_HAPTIC_INTENSITY_PROPERTY_KEY,
                            value: CommandValue::Number(*intensity),
                        });
                    }
                    continue;
                }
                let (interp_code, interp_ref) = match kf.interp {
                    KeyInterp::Hold => (0_u32, None),
                    KeyInterp::Linear => (1_u32, None),
                    KeyInterp::Cubic(ip) => (2_u32, ip.and_then(|p| interp_ids.get(&p).copied())),
                };
                sets.push(Write::SetId {
                    at: at.to_vec(),
                    id: kf_id,
                    property: INTERPOLATING_KEYFRAME_TYPE_PROPERTY_KEY,
                    value: CommandValue::Unsigned(interp_code),
                });
                if let Some(iid) = interp_ref {
                    sets.push(Write::SetId {
                        at: at.to_vec(),
                        id: kf_id,
                        property: INTERPOLATING_KEYFRAME_INTERPOLATOR_ID_PROPERTY_KEY,
                        value: CommandValue::Id(iid),
                    });
                }
                let val_prop = match kf.kind {
                    KEYFRAME_DOUBLE_TYPE_KEY => KEYFRAME_DOUBLE_VALUE_PROPERTY_KEY,
                    KEYFRAME_COLOR_TYPE_KEY => KEYFRAME_COLOR_VALUE_PROPERTY_KEY,
                    KEYFRAME_UINT_TYPE_KEY => KEYFRAME_UINT_VALUE_PROPERTY_KEY,
                    KEYFRAME_BOOL_TYPE_KEY => KEYFRAME_BOOL_VALUE_PROPERTY_KEY,
                    _ => KEYFRAME_STRING_VALUE_PROPERTY_KEY,
                };
                sets.push(Write::SetId {
                    at: at.to_vec(),
                    id: kf_id,
                    property: val_prop,
                    value: kf.value.to_command_value(),
                });
            }
        }
    }
    Ok(anim_id)
}

/// Emit playback starting at `(eval_secs, reverse_half)` for `matched`.
///
/// - Reuses cached scrub-resume definitions (`session.scrub_defs`) whenever the
///   same `(source, target, seek_frame, reverse_half)` is resumed again (and
///   caps per-page cached definitions at [`MAX_SCRUB_DEFS_PER_PAGE`] so
///   repeated seeks never leak unbounded parentless definitions).
/// - For `OneShot`: plays a work-area `LinearAnimation` from `seek_frame` to
///   `end_frame` (or `start_frame` for negative speed).
/// - For `Loop` and `PingPong` resumed mid-cycle: builds a 2-state
///   `StateMachine` (`Entry -> remainder OneShot --(at end)--> full-range Loop/PingPong`)
///   so playback finishes the current cycle from `t` and then loops/ping-pongs
///   across the full `[start_frame, end_frame]` range without permanently
///   narrowing the work area.
#[allow(clippy::too_many_arguments)]
fn emit_resume_playback_with_alloc(
    plan: &Plan,
    matched: &MatchedTimeline,
    query_target: TimelineTarget,
    eval_secs: f32,
    reverse_half: bool,
    page_cache: Option<&SortedVecMap<ScrubDefKey, u64>>,
    mut alloc_ids: impl FnMut(u64) -> Option<u64>,
    writes: &mut Vec<Write>,
) -> Result<Option<(ResumeMotion, Option<(ScrubDefKey, u64)>)>, ScrubError> {
    let parsed = &matched.parsed;
    if parsed.fps == 0 {
        return Ok(None);
    }
    let start_frame = parsed.start_frame();
    let end_frame = parsed.end_frame();
    if end_frame <= start_frame {
        return Ok(None);
    }

    let rate = parsed.rate();
    let seek_frame = (eval_secs * rate).round().clamp(start_frame as f32, end_frame as f32) as u32;

    // OneShot already at terminal frame: the SetId pose already placed the end
    // state; no playback needed.
    if parsed.loop_mode == TimelineLoop::OneShot
        && ((parsed.speed >= 0.0 && seek_frame >= end_frame) || (parsed.speed < 0.0 && seek_frame <= start_frame))
    {
        return Ok(None);
    }

    // Collect matching keyed objects and compact target slots.
    let mut active_keyed: Vec<(&ParsedKeyedObject, u32)> = Vec::new();
    let mut play_targets: Vec<Option<ObjectRef>> = Vec::new();
    let mut engine_to_slot: CompactMap<u64, u32> = CompactMap::new();
    for ko in &parsed.keyed_objects {
        let Some(slot_info) = matched.slots.get(ko.slot as usize) else { continue };
        if !slot_matches_target(plan, matched.info.component, slot_info, query_target) {
            continue;
        }
        let Some(eid) = slot_info.engine_id else { continue };
        let has_frames = ko.properties.iter().any(|p| !p.frames.is_empty());
        if !has_frames {
            continue;
        }
        let new_slot = if let Some(&existing) = engine_to_slot.get(&eid) {
            existing
        } else {
            let Ok(idx) = u32::try_from(play_targets.len()) else {
                return Err(ScrubError::IdsRanOut);
            };
            play_targets.push(Some(ObjectRef::Id(eid)));
            engine_to_slot.insert(eid, idx);
            idx
        };
        active_keyed.push((ko, new_slot));
    }
    if active_keyed.is_empty() {
        return Ok(None);
    }

    // Fast path 1: playing from the timeline's own start frame on the whole
    // timeline with an existing live `LinearAnimation` definition.
    let at_start = !reverse_half
        && ((parsed.speed >= 0.0 && seek_frame == start_frame)
            || (parsed.speed < 0.0 && seek_frame == end_frame));
    if at_start
        && query_target == TimelineTarget::Artboard
        && let Some(existing_def_id) = matched.info.definition_id
    {
        let full_targets: Vec<Option<ObjectRef>> = matched
            .slots
            .iter()
            .map(|s| s.engine_id.map(ObjectRef::Id))
            .collect();
        let motion_id = alloc_ids(1).ok_or(ScrubError::IdsRanOut)?;
        writes.push(Write::Play {
            at: matched.engine_path.clone(),
            motion: motion_id,
            definition: existing_def_id,
            targets: full_targets,
        });
        return Ok(Some((
            ResumeMotion {
                engine_path: matched.engine_path.clone(),
                engine_motion_id: motion_id,
            },
            None,
        )));
    }

    // Fast path 2: reuse a cached scrub-resume definition for this exact
    // `(engine_path, source, target, seek_frame, reverse_half)` — zero new Create objects!
    let cache_key = ScrubDefKey::new(
        &matched.engine_path,
        matched.info.source,
        query_target,
        seek_frame,
        reverse_half,
    );
    if let Some(&cached_def_id) = page_cache.and_then(|m| m.get(&cache_key)) {
        let motion_id = alloc_ids(1).ok_or(ScrubError::IdsRanOut)?;
        writes.push(Write::Play {
            at: matched.engine_path.clone(),
            motion: motion_id,
            definition: cached_def_id,
            targets: play_targets,
        });
        return Ok(Some((
            ResumeMotion {
                engine_path: matched.engine_path.clone(),
                engine_motion_id: motion_id,
            },
            None,
        )));
    }

    // Bounded cache guard: if this page already hit `MAX_SCRUB_DEFS_PER_PAGE`,
    // fall back to playing the existing full-range definition (if available)
    // instead of leaking unbounded parentless definition objects.
    let cached_count = page_cache.map_or(0, SortedVecMap::len);
    if cached_count >= MAX_SCRUB_DEFS_PER_PAGE {
        if let Some(existing_def_id) = matched.info.definition_id {
            let full_targets: Vec<Option<ObjectRef>> = matched
                .slots
                .iter()
                .map(|s| s.engine_id.map(ObjectRef::Id))
                .collect();
            let motion_id = alloc_ids(1).ok_or(ScrubError::IdsRanOut)?;
            writes.push(Write::Play {
                at: matched.engine_path.clone(),
                motion: motion_id,
                definition: existing_def_id,
                targets: full_targets,
            });
            return Ok(Some((
                ResumeMotion {
                    engine_path: matched.engine_path.clone(),
                    engine_motion_id: motion_id,
                },
                None,
            )));
        }
        return Ok(None);
    }

    // Determine effective speed & remainder bounds.
    let remainder_speed = if reverse_half { -parsed.speed } else { parsed.speed };
    let (ws, we) = if remainder_speed >= 0.0 {
        if seek_frame >= end_frame {
            (start_frame, end_frame)
        } else {
            (seek_frame, end_frame)
        }
    } else if seek_frame <= start_frame {
        (start_frame, end_frame)
    } else {
        (start_frame, seek_frame)
    };
    let is_looping_mid_cycle = parsed.loop_mode != TimelineLoop::OneShot
        && (ws != start_frame || we != end_frame || reverse_half);

    // Collect referenced interpolators.
    let mut used_interps: EncodedSet<u32> = EncodedSet::new();
    for (ko, _) in &active_keyed {
        for kp in &ko.properties {
            for kf in &kp.frames {
                if let KeyInterp::Cubic(Some(ip)) = kf.interp
                    && matched.interpolators.contains_key(&ip)
                {
                    used_interps.insert(ip);
                }
            }
        }
    }

    let mut single_anim_parts: u64 = 1; // LinearAnimation
    for (ko, _) in &active_keyed {
        single_anim_parts = single_anim_parts.checked_add(1).ok_or(ScrubError::IdsRanOut)?;
        for kp in &ko.properties {
            if kp.frames.is_empty() {
                continue;
            }
            single_anim_parts = single_anim_parts.checked_add(1).ok_or(ScrubError::IdsRanOut)?;
            let kf_len = u64::try_from(kp.frames.len()).map_err(|_| ScrubError::IdsRanOut)?;
            single_anim_parts = single_anim_parts.checked_add(kf_len).ok_or(ScrubError::IdsRanOut)?;
        }
    }

    let mut part_count: u64 = u64::try_from(used_interps.len()).map_err(|_| ScrubError::IdsRanOut)?;
    part_count = part_count.checked_add(single_anim_parts).ok_or(ScrubError::IdsRanOut)?;
    if is_looping_mid_cycle {
        // Second full-range LinearAnimation + StateMachine (1) + Layer (1)
        // + Entry/Any/Exit (3) + EntryTransition (1) + 2 AnimationStates (2)
        // + EndTransition (1) = 9 parts.
        part_count = part_count.checked_add(single_anim_parts).ok_or(ScrubError::IdsRanOut)?;
        part_count = part_count.checked_add(9).ok_or(ScrubError::IdsRanOut)?;
    }
    let total_alloc = part_count.checked_add(1).ok_or(ScrubError::IdsRanOut)?;
    let base_id = alloc_ids(total_alloc).ok_or(ScrubError::IdsRanOut)?;
    let mut cursor = base_id;
    let mut next_id = || -> Result<u64, ScrubError> {
        let id = cursor;
        cursor = cursor.checked_add(1).ok_or(ScrubError::IdsRanOut)?;
        Ok(id)
    };

    let at = matched.engine_path.clone();
    let mut creates: Vec<Write> = Vec::new();
    let mut sets: Vec<Write> = Vec::new();

    // 1. Shared interpolators.
    let mut interp_ids: EncodedMap<u32, u64> = EncodedMap::new();
    for ip in used_interps {
        let Some(curve) = matched.interpolators.get(&ip).copied() else { continue };
        let id = next_id()?;
        interp_ids.insert(ip, id);
        creates.push(Write::Create {
            at: at.clone(),
            id,
            kind: CUBIC_EASE_INTERPOLATOR_TYPE_KEY,
            parent: None,
            after: None,
        });
        for (prop_key, val) in [
            (CUBIC_X1_PROPERTY_KEY, curve.x1),
            (CUBIC_Y1_PROPERTY_KEY, curve.y1),
            (CUBIC_X2_PROPERTY_KEY, curve.x2),
            (CUBIC_Y2_PROPERTY_KEY, curve.y2),
        ] {
            sets.push(Write::SetId {
                at: at.clone(),
                id,
                property: prop_key,
                value: CommandValue::Number(val),
            });
        }
    }

    let loop_raw = match parsed.loop_mode {
        TimelineLoop::OneShot => 0_u32,
        TimelineLoop::Loop => 1_u32,
        TimelineLoop::PingPong => 2_u32,
    };

    let play_def_id = if is_looping_mid_cycle {
        // 2a. Remainder OneShot clip from `seek_frame` to cycle boundary.
        let remainder_anim_id = emit_linear_animation_parts(
            &at,
            parsed,
            &active_keyed,
            &interp_ids,
            remainder_speed,
            0, // OneShot
            Some((ws, we)),
            &mut next_id,
            &mut creates,
            &mut sets,
        )?;
        // 2b. Full-range Loop/PingPong clip over the original `[start_frame, end_frame]`.
        let full_speed = if parsed.loop_mode == TimelineLoop::PingPong && !reverse_half {
            // Remainder finished at `end_frame`, so PingPong continues backward from `end_frame`.
            -parsed.speed
        } else {
            parsed.speed
        };
        let full_work = parsed.enable_work_area.then_some((start_frame, end_frame));
        let full_anim_id = emit_linear_animation_parts(
            &at,
            parsed,
            &active_keyed,
            &interp_ids,
            full_speed,
            loop_raw,
            full_work,
            &mut next_id,
            &mut creates,
            &mut sets,
        )?;

        // 2c. 1-layer StateMachine: Entry(0) -> remainder(3) --at_end--> full(4).
        let sm_id = next_id()?;
        creates.push(Write::Create {
            at: at.clone(),
            id: sm_id,
            kind: STATE_MACHINE_TYPE_KEY,
            parent: None,
            after: None,
        });
        let layer_id = next_id()?;
        creates.push(Write::Create {
            at: at.clone(),
            id: layer_id,
            kind: STATE_MACHINE_LAYER_TYPE_KEY,
            parent: None,
            after: None,
        });
        let entry_id = next_id()?;
        creates.push(Write::Create {
            at: at.clone(),
            id: entry_id,
            kind: ENTRY_STATE_TYPE_KEY,
            parent: None,
            after: None,
        });
        let tr_start_id = next_id()?;
        creates.push(Write::Create {
            at: at.clone(),
            id: tr_start_id,
            kind: STATE_TRANSITION_TYPE_KEY,
            parent: None,
            after: None,
        });
        sets.push(Write::SetId {
            at: at.clone(),
            id: tr_start_id,
            property: STATE_TRANSITION_STATE_TO_ID_PROPERTY_KEY,
            value: CommandValue::Unsigned(3),
        });
        let any_id = next_id()?;
        creates.push(Write::Create {
            at: at.clone(),
            id: any_id,
            kind: ANY_STATE_TYPE_KEY,
            parent: None,
            after: None,
        });
        let exit_id = next_id()?;
        creates.push(Write::Create {
            at: at.clone(),
            id: exit_id,
            kind: EXIT_STATE_TYPE_KEY,
            parent: None,
            after: None,
        });
        let rem_state_id = next_id()?;
        creates.push(Write::Create {
            at: at.clone(),
            id: rem_state_id,
            kind: ANIMATION_STATE_TYPE_KEY,
            parent: None,
            after: None,
        });
        sets.push(Write::SetId {
            at: at.clone(),
            id: rem_state_id,
            property: ANIMATION_STATE_ANIMATION_ID_PROPERTY_KEY,
            value: CommandValue::Id(remainder_anim_id),
        });
        let tr_loop_id = next_id()?;
        creates.push(Write::Create {
            at: at.clone(),
            id: tr_loop_id,
            kind: STATE_TRANSITION_TYPE_KEY,
            parent: None,
            after: None,
        });
        sets.push(Write::SetId {
            at: at.clone(),
            id: tr_loop_id,
            property: STATE_TRANSITION_STATE_TO_ID_PROPERTY_KEY,
            value: CommandValue::Unsigned(4),
        });
        sets.push(Write::SetId {
            at: at.clone(),
            id: tr_loop_id,
            property: STATE_TRANSITION_FLAGS_PROPERTY_KEY,
            value: CommandValue::Unsigned(TRANSITION_AT_END_FLAGS),
        });
        sets.push(Write::SetId {
            at: at.clone(),
            id: tr_loop_id,
            property: STATE_TRANSITION_EXIT_TIME_PROPERTY_KEY,
            value: CommandValue::Unsigned(100),
        });
        let full_state_id = next_id()?;
        creates.push(Write::Create {
            at: at.clone(),
            id: full_state_id,
            kind: ANIMATION_STATE_TYPE_KEY,
            parent: None,
            after: None,
        });
        sets.push(Write::SetId {
            at: at.clone(),
            id: full_state_id,
            property: ANIMATION_STATE_ANIMATION_ID_PROPERTY_KEY,
            value: CommandValue::Id(full_anim_id),
        });
        sm_id
    } else {
        // OneShot (or full-range single-element subset): single LinearAnimation.
        let work_opt = if ws != start_frame || we != end_frame || parsed.enable_work_area {
            Some((ws, we))
        } else {
            None
        };
        emit_linear_animation_parts(
            &at,
            parsed,
            &active_keyed,
            &interp_ids,
            parsed.speed,
            loop_raw,
            work_opt,
            &mut next_id,
            &mut creates,
            &mut sets,
        )?
    };

    let motion_id = next_id()?;
    writes.append(&mut creates);
    writes.append(&mut sets);
    writes.push(Write::Play {
        at: at.clone(),
        motion: motion_id,
        definition: play_def_id,
        targets: play_targets,
    });

    Ok(Some((
        ResumeMotion {
            engine_path: at,
            engine_motion_id: motion_id,
        },
        Some((cache_key, play_def_id)),
    )))
}

/// Public seek/hold implementation for [`Session::seek_keyframes`].
pub(crate) fn seek_keyframes(
    session: &mut Session,
    presentation: Presentation,
    query: &TimelineQuery<'_>,
    time_secs: f32,
    paused: bool,
) -> Result<Vec<Write>, ScrubError> {
    if !time_secs.is_finite() {
        return Err(ScrubError::InvalidTime);
    }
    let (bottom, matched) = collect_matched_timelines(session, presentation, query)?;
    if matched.is_empty() {
        return Err(ScrubError::NoMatchingTimeline);
    }

    // Verify at least one matched timeline has live command-built targets
    // (including haptic-only timelines whose bound player owner target is live).
    let mut set_writes: Vec<Write> = Vec::new();
    let mut has_live_target = false;
    let mut eval_times: Vec<(f32, bool)> = Vec::with_capacity(matched.len());
    for item in &matched {
        let (local_t, reverse_half) = item.parsed.local_time_and_direction_at(time_secs);
        eval_times.push((local_t, reverse_half));
        for ko in &item.parsed.keyed_objects {
            let Some(slot_info) = item.slots.get(ko.slot as usize) else { continue };
            if !slot_matches_target(&session.plan, item.info.component, slot_info, query.target) {
                continue;
            }
            let Some(engine_id) = slot_info.engine_id else { continue };
            for kp in &ko.properties {
                if kp.is_haptic() {
                    if !kp.frames.is_empty() {
                        has_live_target = true;
                    }
                    continue;
                }
                if let Some(val) = evaluate_property(kp, item.parsed.fps, local_t, &item.interpolators) {
                    has_live_target = true;
                    set_writes.push(Write::SetId {
                        at: item.engine_path.clone(),
                        id: engine_id,
                        property: kp.property_key,
                        value: val,
                    });
                }
            }
        }
    }
    if !has_live_target {
        return Err(ScrubError::NoLiveTargets);
    }

    let mut writes: Vec<Write> = Vec::new();

    // Clone current hold state so we only commit after `queue_instance_writes` succeeds.
    let mut hold = session
        .keyframes_holds
        .get(&presentation.instance)
        .cloned()
        .unwrap_or_default();
    for prev_resume in hold.resume_motions.drain(..) {
        writes.push(Write::End {
            at: prev_resume.engine_path,
            motion: prev_resume.engine_motion_id,
        });
    }

    // 2. End any affected live motions that aren't already paused by `hold`.
    for item in &matched {
        if let Some((kind, engine_motion_id)) = item.live_motion_ref {
            let already_paused = hold
                .paused_motions
                .iter()
                .any(|p| p.kind == kind && p.engine_motion_id == engine_motion_id);
            if !already_paused {
                writes.push(Write::End {
                    at: item.engine_path.clone(),
                    motion: engine_motion_id,
                });
                // Replace any older paused record for the same slot, or push new.
                if let Some(existing) = hold.paused_motions.iter_mut().find(|p| p.kind == kind) {
                    existing.engine_motion_id = engine_motion_id;
                    existing.engine_path = item.engine_path.clone();
                } else {
                    hold.paused_motions.push(PausedMotion {
                        kind,
                        engine_path: item.engine_path.clone(),
                        engine_motion_id,
                    });
                }
            }
        }
    }

    // 3. Emit evaluated `SetId` writes at `time_secs` (already in live engine IDs!).
    writes.append(&mut set_writes);

    // 4. If `!paused`, start playback from `time_secs`.
    let mut new_cached_defs: Vec<(ScrubDefKey, u64)> = Vec::new();
    if !paused {
        let mut working_cache = session.scrub_defs.get(&bottom).cloned().unwrap_or_default();
        let plan = session.plan.clone();
        for (item, &(local_t, reverse_half)) in matched.iter().zip(eval_times.iter()) {
            if let Some((resumed, cached)) = emit_resume_playback_with_alloc(
                &plan,
                item,
                query.target,
                local_t,
                reverse_half,
                Some(&working_cache),
                |count| session.alloc_surface_ids(bottom, count),
                &mut writes,
            )? {
                hold.resume_motions.push(resumed);
                if let Some((k, def_id)) = cached {
                    working_cache.insert(k.clone(), def_id);
                    new_cached_defs.push((k, def_id));
                }
            }
        }
    }

    // 5. Lower & queue writes onto `presentation.instance` for the next round.
    session
        .queue_instance_writes(presentation.instance, &writes)
        .map_err(|()| ScrubError::DriverFailed)?;

    // Commit state only after queuing succeeds.
    if !new_cached_defs.is_empty()
        && let Some(page_cache) = session.scrub_defs.get_or_default(bottom)
    {
        for (k, def_id) in new_cached_defs {
            page_cache.insert(k, def_id);
        }
    }
    hold.time_secs = time_secs;
    hold.paused = paused;
    session.keyframes_holds.insert(presentation.instance, hold);

    // Mirror onto any attached Duo peer displays.
    session.mirror_seek_keyframes_to_peers(presentation, query, time_secs, paused);

    Ok(writes)
}

/// Resume playback from the currently held scrub timestamp (or `0.0` if not
/// currently held) for matching timelines on `presentation`.
pub(crate) fn resume_keyframes(
    session: &mut Session,
    presentation: Presentation,
    query: &TimelineQuery<'_>,
) -> Result<Vec<Write>, ScrubError> {
    let time_secs = session
        .keyframes_holds
        .get(&presentation.instance)
        .map_or(0.0, |h| h.time_secs);
    seek_keyframes(session, presentation, query, time_secs, false)
}

/// Release any active keyframes hold on `presentation`, ending scrub-resume
/// playback motions and restarting the presentation's paused live motions.
pub(crate) fn release_keyframes_hold(
    session: &mut Session,
    presentation: Presentation,
) -> Result<Vec<Write>, ScrubError> {
    if !session.current(presentation) {
        return Err(ScrubError::UnknownInstance);
    }
    let Some(hold) = session.keyframes_holds.get(&presentation.instance).cloned() else {
        return Ok(Vec::new());
    };

    let bottom = session.page_bottom_for(presentation.instance);
    let inst = Instance(presentation.instance);
    let stack = on_stack(session.device.alive.copy.as_ref());
    let root_comp = stack
        .iter()
        .find(|one| one.instance == inst)
        .and_then(|one| one.component(session.plan.tables()))
        .ok_or(ScrubError::UnknownInstance)?;

    let mut writes: Vec<Write> = Vec::new();
    for r in hold.resume_motions {
        writes.push(Write::End {
            at: r.engine_path,
            motion: r.engine_motion_id,
        });
    }

    // Collect restart specs first so we can allocate fresh monotonic IDs cleanly.
    enum RestartSpec {
        Motion {
            nested_index: Option<u32>,
            motion_offset: usize,
            engine_path: Vec<Step>,
            definition: u64,
            targets: Vec<Option<ObjectRef>>,
            inputs: Vec<(u64, CommandValue)>,
        },
        Follow {
            nested_index: Option<u32>,
            follow_offset: usize,
            engine_path: Vec<Step>,
            definition: u64,
            targets: Vec<ObjectRef>,
            source: Option<ObjectRef>,
        },
    }

    let mut restarts: Vec<RestartSpec> = Vec::new();
    {
        let t = session.plan.tables();
        let iv = session
            .device
            .alive
            .view
            .of(inst)
            .ok_or(ScrubError::UnknownInstance)?;
        for paused in &hold.paused_motions {
            match paused.kind {
                PausedKind::Motion {
                    nested_index,
                    motion_offset,
                } => {
                    let comp = match nested_index {
                        None => Some(root_comp),
                        Some(idx) => usize::try_from(idx)
                            .ok()
                            .and_then(|i| nested_component_in(&session.plan, &iv.nested, i)),
                    };
                    let state = match nested_index {
                        None => iv.state.as_ref(),
                        Some(idx) => usize::try_from(idx).ok().and_then(|i| iv.nested.get(i)).map(|n| &n.state),
                    };
                    let (Some(comp), Some(state)) = (comp, state) else { continue };
                    let Some(lm) = state.live_motions.get(motion_offset).and_then(|m| m.as_ref()) else {
                        continue;
                    };
                    // Only restart if nux-machine didn't already replace this live motion.
                    if session.to_engine_id(presentation.instance, lm.motion) != paused.engine_motion_id {
                        continue;
                    }
                    let first_motion = t.motions.partition_point(|row| row.component < comp);
                    let Some(motion_row) = t.motions_of(comp).get(motion_offset) else { continue };
                    let Ok(motion_u32) = u32::try_from(first_motion.saturating_add(motion_offset)) else {
                        continue;
                    };
                    let motion_id = MotionId(motion_u32);
                    let Some(def_machine) = lm.def_base.checked_add(u64::from(motion_row.definition)) else {
                        continue;
                    };
                    let definition = session.to_engine_id(presentation.instance, def_machine);
                    let targets = lm
                        .targets
                        .iter()
                        .map(|opt| {
                            opt.map(|r| match r {
                                ObjectRef::File(o) => ObjectRef::File(o),
                                ObjectRef::Id(id) => ObjectRef::Id(session.to_engine_id(presentation.instance, id)),
                            })
                        })
                        .collect();
                    let mut inputs = Vec::new();
                    if let (Some(comp_row), Some(input_rows)) =
                        (t.components.get(comp.index()), t.motion_inputs_of(motion_id))
                    {
                        for mi in input_rows {
                            let Some(offset) = mi.input.0.checked_sub(comp_row.inputs.start) else { continue };
                            let Some(Some(Value::Bool(holds))) = state.inputs.get(offset as usize) else {
                                continue;
                            };
                            let Some(in_machine) = lm.def_base.checked_add(u64::from(mi.part)) else { continue };
                            let in_engine = session.to_engine_id(presentation.instance, in_machine);
                            inputs.push((in_engine, CommandValue::Number(if *holds { 1.0 } else { 0.0 })));
                        }
                    }
                    restarts.push(RestartSpec::Motion {
                        nested_index,
                        motion_offset,
                        engine_path: paused.engine_path.clone(),
                        definition,
                        targets,
                        inputs,
                    });
                }
                PausedKind::Follow {
                    nested_index,
                    follow_offset,
                } => {
                    let comp = match nested_index {
                        None => Some(root_comp),
                        Some(idx) => usize::try_from(idx)
                            .ok()
                            .and_then(|i| nested_component_in(&session.plan, &iv.nested, i)),
                    };
                    let state = match nested_index {
                        None => iv.state.as_ref(),
                        Some(idx) => usize::try_from(idx).ok().and_then(|i| iv.nested.get(i)).map(|n| &n.state),
                    };
                    let (Some(comp), Some(state)) = (comp, state) else { continue };
                    let Some((fm_motion, fm_source)) = state.follow_motions.get(follow_offset).copied().flatten() else {
                        continue;
                    };
                    if session.to_engine_id(presentation.instance, fm_motion) != paused.engine_motion_id {
                        continue;
                    }
                    let first_follow = t.follows.partition_point(|row| row.component < comp);
                    let Ok(follow_u32) = u32::try_from(first_follow.saturating_add(follow_offset)) else {
                        continue;
                    };
                    let follow_id = FollowId(follow_u32);
                    let Some(follow_row) = t.follows_of(comp).get(follow_offset) else { continue };
                    let Some(def_base) = state
                        .follow_defs
                        .iter()
                        .find(|(fid, _)| *fid == follow_id)
                        .map(|(_, base)| *base)
                        .or_else(|| {
                            iv.state
                                .as_ref()
                                .and_then(|root_st| root_st.follow_defs.iter().find(|(fid, _)| *fid == follow_id).map(|(_, base)| *base))
                        })
                    else {
                        continue;
                    };
                    let Some(def_machine) = def_base.checked_add(u64::from(follow_row.animation)) else {
                        continue;
                    };
                    let definition = session.to_engine_id(presentation.instance, def_machine);
                    let target_rows = t.follow_targets_of(follow_id).unwrap_or(&[]);
                    let mut targets = Vec::with_capacity(target_rows.len());
                    let mut all_resolved = true;
                    for tr in target_rows {
                        match tr.target {
                            FollowRef::File(o) => targets.push(ObjectRef::File(o)),
                            FollowRef::Made { element, position } => {
                                if let Some(mid) = resolve_made_machine_id(&session.plan, state, element, position) {
                                    targets.push(ObjectRef::Id(session.to_engine_id(presentation.instance, mid)));
                                } else {
                                    all_resolved = false;
                                    break;
                                }
                            }
                            FollowRef::Presentation => {
                                all_resolved = false;
                                break;
                            }
                        }
                    }
                    if !all_resolved {
                        continue;
                    }
                    let source = fm_source.map(|r| match r {
                        ObjectRef::File(o) => ObjectRef::File(o),
                        ObjectRef::Id(id) => ObjectRef::Id(session.to_engine_id(presentation.instance, id)),
                    });
                    restarts.push(RestartSpec::Follow {
                        nested_index,
                        follow_offset,
                        engine_path: paused.engine_path.clone(),
                        definition,
                        targets,
                        source,
                    });
                }
            }
        }
    }

    // Build writes and pending view updates first; only commit view/hold
    // mutations after `queue_instance_writes` succeeds (atomic on failure).
    enum PendingMotionUpdate {
        Motion { nested_index: Option<u32>, motion_offset: usize, new_id: u64 },
        Follow { nested_index: Option<u32>, follow_offset: usize, new_id: u64 },
    }
    let mut updates: Vec<PendingMotionUpdate> = Vec::with_capacity(restarts.len());
    for spec in restarts {
        let new_motion_id = session.alloc_surface_ids(bottom, 1).ok_or(ScrubError::IdsRanOut)?;
        match spec {
            RestartSpec::Motion {
                nested_index,
                motion_offset,
                engine_path,
                definition,
                targets,
                inputs,
            } => {
                updates.push(PendingMotionUpdate::Motion {
                    nested_index,
                    motion_offset,
                    new_id: new_motion_id,
                });
                writes.push(Write::Play {
                    at: engine_path.clone(),
                    motion: new_motion_id,
                    definition,
                    targets,
                });
                for (input, value) in inputs {
                    writes.push(Write::MotionInput {
                        at: engine_path.clone(),
                        motion: new_motion_id,
                        input,
                        value,
                    });
                }
            }
            RestartSpec::Follow {
                nested_index,
                follow_offset,
                engine_path,
                definition,
                targets,
                source,
            } => {
                updates.push(PendingMotionUpdate::Follow {
                    nested_index,
                    follow_offset,
                    new_id: new_motion_id,
                });
                writes.push(Write::PlayFollow {
                    at: engine_path,
                    motion: new_motion_id,
                    definition,
                    targets,
                    source,
                });
            }
        }
    }

    if !writes.is_empty() {
        session
            .queue_instance_writes(presentation.instance, &writes)
            .map_err(|()| ScrubError::DriverFailed)?;
    }

    // Commit view updates and remove hold atomically now that queuing succeeded.
    for upd in updates {
        if let Some(iv) = session.device.alive.view.instances.iter_mut().find(|iv| iv.instance == inst) {
            match upd {
                PendingMotionUpdate::Motion {
                    nested_index,
                    motion_offset,
                    new_id,
                } => {
                    let state = match nested_index {
                        None => iv.state.as_mut(),
                        Some(idx) => usize::try_from(idx)
                            .ok()
                            .and_then(|i| iv.nested.get_mut(i))
                            .map(|n| &mut n.state),
                    };
                    if let Some(lm) = state
                        .and_then(|s| s.live_motions.get_mut(motion_offset))
                        .and_then(|m| m.as_mut())
                    {
                        lm.motion = new_id;
                    }
                }
                PendingMotionUpdate::Follow {
                    nested_index,
                    follow_offset,
                    new_id,
                } => {
                    let state = match nested_index {
                        None => iv.state.as_mut(),
                        Some(idx) => usize::try_from(idx)
                            .ok()
                            .and_then(|i| iv.nested.get_mut(i))
                            .map(|n| &mut n.state),
                    };
                    if let Some((fm_motion, _)) = state
                        .and_then(|s| s.follow_motions.get_mut(follow_offset))
                        .and_then(|f| f.as_mut())
                    {
                        *fm_motion = new_id;
                    }
                }
            }
        }
    }
    session.keyframes_holds.remove(&presentation.instance);

    // Mirror release onto any attached Duo peer displays.
    session.mirror_release_keyframes_to_peers(presentation);

    Ok(writes)
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]
mod tests {
    use primer_compile::{Header, compile_with_scene};
    use nux_machine::{CommandValue, Instance, Write};
    use primer_plan::{ComponentId, Plan, encode_plan};
    use nux_scene_driver::Operation;

    use crate::{ElementKey, Presentation, ScrubError, Session, TimelineLoop, TimelineQuery};

    struct Built {
        plan: Plan,
        plan_bytes: Vec<u8>,
        names: primer_plan::SceneNames,
    }

    fn build_empty(source: &str, _event: &str) -> Built {
        let files = [("main.pr", source)];
        let (plan, names, scene) = compile_with_scene(
            &files,
            "main",
            &Header {
                app: "app",
                experience: "scrub",
                version: 1,
            },
        )
        .unwrap_or_else(|refused| panic!("compile failed: {refused:#?}"));
        assert!(scene.file.is_empty(), "expected empty command-built surface");
        let plan_bytes = encode_plan(plan.tables()).expect("encode plan");
        Built {
            plan,
            plan_bytes,
            names,
        }
    }

    fn start_session(built: &Built, event: &str) -> (Session, Presentation) {
        let (mut session, _) = Session::open(&built.plan_bytes).expect("open");
        session.delivery().unwrap().start(event, 100).expect("start");
        let pres = session.presented(0).expect("root presented").presentation;
        (session, pres)
    }

    fn component_by_name(plan: &Plan, name: &str) -> ComponentId {
        let t = plan.tables();
        t.components
            .iter()
            .enumerate()
            .find_map(|(i, c)| (t.string(c.name) == Some(name)).then_some(ComponentId(i as u32)))
            .expect("component exists")
    }

    fn drain_round(session: &mut Session, pres: Presentation) -> Vec<Operation> {
        let mut ops = Vec::new();
        session
            .round(pres, true, &[], &mut |op| {
                ops.push(op.clone());
                true
            })
            .expect("round");
        ops
    }

    fn live_element_id(session: &Session, names: &primer_plan::SceneNames, pres: Presentation, comp_name: &str, id: &str) -> (ComponentId, primer_plan::ElementId, u64) {
        let plan = session.plan();
        let comp = component_by_name(plan, comp_name);
        let obj = names.object(comp, id).expect("named object");
        let (el, pos) = plan.made_object(comp, obj).expect("made object");
        let iv = session.device().alive.view.of(Instance(pres.instance)).expect("iv");
        let base = iv.state.as_ref().and_then(|s| s.made_with).expect("made_with");
        let before = plan.instance_place(el).expect("instance_place");
        let machine_id = base + before + u64::from(pos);
        (comp, el, session.live_object_id(pres, machine_id))
    }

    fn element_key(built: &Built, comp_name: &str, id: &str) -> ElementKey {
        let comp = component_by_name(&built.plan, comp_name);
        let obj = built.names.object(comp, id).expect("obj");
        let (el, _) = built.plan.made_object(comp, obj).expect("made");
        let start = built.plan.tables().elements.partition_point(|row| row.component < comp) as u32;
        ElementKey {
            component: comp,
            element: el.0 - start,
        }
    }

    #[test]
    fn seek_keyframes_at_start_mid_end_paused_and_resume_and_release() {
        let src = r##"
routes nav
  home "/"

event client opened()

keyframes fade_slide
  0% opacity=0 background-color="#FF0000"
  100% opacity=1 background-color="#0000FF"

component App
  on opened
    begin

  action begin
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column id="home_col" width="100%" height="100%"
      box id="card" width=100 height=100 opacity=0.2 background-color="#FF0000" animation="fade_slide 1000ms linear"
"##;
        let built = build_empty(src, "opened");
        let (mut session, home) = start_session(&built, "opened");
        drain_round(&mut session, home);

        let (comp, card_el, card_engine_id) = live_element_id(&session, &built.names, home, "Home", "card");

        // 1. Timeline lookup by (component, element) returns the exact live timeline.
        let timelines = session
            .timelines_for(home, &TimelineQuery::new().component(comp).element(card_el))
            .expect("timelines_for");
        assert_eq!(timelines.len(), 1, "expected 1 timeline for card, got {timelines:?}");
        let tl = &timelines[0];
        assert_eq!(tl.component, comp);
        assert_eq!(tl.name, "motion0");
        assert!(tl.is_live);
        assert!(!tl.is_auxiliary);
        assert_eq!(tl.loop_mode, TimelineLoop::OneShot);
        assert!((tl.duration_secs - 1.0).abs() < 1e-3, "duration={}", tl.duration_secs);
        assert!(tl.live_motion_id.is_some());
        assert!(tl.definition_id.is_some());
        assert!(tl.target_elements.contains(&card_el));
        assert!(tl.target_engine_ids.contains(&card_engine_id));

        let orig_motion_id = tl.live_motion_id.unwrap();

        // 2. Seek to t = 0.0 (paused) -> ends live motion and sets opacity=0.0, color=#FFFF0000.
        let query = TimelineQuery::new().component(comp).element(card_el).name("motion0");
        let writes_0 = session.seek_keyframes(home, &query, 0.0, true).expect("seek 0.0");
        assert!(
            writes_0.iter().any(|w| matches!(w, Write::End { motion, .. } if *motion == orig_motion_id)),
            "expected End for live motion {orig_motion_id}, got: {writes_0:?}"
        );
        assert!(
            writes_0.iter().any(|w| matches!(
                w,
                Write::SetId { id, value: CommandValue::Number(v), .. }
                    if *id == card_engine_id && (*v - 0.0).abs() < 1e-4
            )),
            "expected opacity 0.0 at t=0.0, got: {writes_0:?}"
        );
        assert!(
            writes_0.iter().any(|w| matches!(
                w,
                Write::SetId { value: CommandValue::Color(c), .. } if *c == 0xFFFF_0000
            )),
            "expected red color #FFFF0000 at t=0.0, got: {writes_0:?}"
        );
        let hold = session.keyframes_hold(home).expect("hold recorded");
        assert!(hold.paused);
        assert!((hold.time_secs - 0.0).abs() < 1e-6);
        assert_eq!(hold.paused_motions, vec![orig_motion_id]);
        assert!(hold.resume_motions.is_empty());
        assert!(!drain_round(&mut session, home).is_empty());

        // 3. Seek to mid-keyframe t = 0.5 (paused) -> NO duplicate End, opacity=0.5, interpolated color!
        let writes_mid = session.seek_keyframes(home, &query, 0.5, true).expect("seek 0.5");
        assert!(
            !writes_mid.iter().any(|w| matches!(w, Write::End { .. })),
            "must not emit duplicate End while already paused: {writes_mid:?}"
        );
        assert!(
            writes_mid.iter().any(|w| matches!(
                w,
                Write::SetId { id, value: CommandValue::Number(v), .. }
                    if *id == card_engine_id && (*v - 0.5).abs() < 1e-3
            )),
            "expected opacity ~0.5 at t=0.5, got: {writes_mid:?}"
        );
        assert!(
            writes_mid.iter().any(|w| matches!(
                w,
                Write::SetId { value: CommandValue::Color(c), .. }
                    if ((*c >> 16) & 0xFF) == 128 && (*c & 0xFF) == 128
            )),
            "expected midpoint purple color at t=0.5, got: {writes_mid:?}"
        );
        drain_round(&mut session, home);

        // 4. Seek to end t = 1.0 (paused) -> opacity=1.0, blue color #FF0000FF.
        let writes_end = session.seek_keyframes(home, &query, 1.0, true).expect("seek 1.0");
        assert!(
            writes_end.iter().any(|w| matches!(
                w,
                Write::SetId { id, value: CommandValue::Number(v), .. }
                    if *id == card_engine_id && (*v - 1.0).abs() < 1e-3
            )),
            "expected opacity 1.0 at t=1.0, got: {writes_end:?}"
        );
        assert!(
            writes_end.iter().any(|w| matches!(
                w,
                Write::SetId { value: CommandValue::Color(c), .. } if *c == 0xFF00_00FF
            )),
            "expected blue color #FF0000FF at t=1.0, got: {writes_end:?}"
        );
        drain_round(&mut session, home);

        // 5. Seek back to 0.4 paused, then resume playback from 0.4 -> creates seeked work-area clip + Play!
        session.seek_keyframes(home, &query, 0.4, true).expect("seek 0.4");
        drain_round(&mut session, home);
        let writes_resume = session.resume_keyframes(home, &query).expect("resume from 0.4");
        assert!(
            writes_resume.iter().any(|w| matches!(w, Write::Play { .. })),
            "expected Play when resuming from 0.4s, got: {writes_resume:?}"
        );
        assert!(
            writes_resume.iter().any(|w| matches!(
                w,
                Write::SetId { property, value: CommandValue::Unsigned(ws), .. }
                    if *property == super::LINEAR_ANIMATION_WORK_START_PROPERTY_KEY && *ws == 400
            )),
            "expected workStart=400ms on resumed clip, got: {writes_resume:?}"
        );
        let hold_resumed = session.keyframes_hold(home).expect("hold resumed");
        assert!(!hold_resumed.paused);
        assert_eq!(hold_resumed.resume_motions.len(), 1);
        let resume_motion_id = hold_resumed.resume_motions[0];
        drain_round(&mut session, home);

        // 6. Release hold -> ends resume motion and restarts original live motion!
        let writes_release = session.release_keyframes_hold(home).expect("release hold");
        assert!(
            writes_release
                .iter()
                .any(|w| matches!(w, Write::End { motion, .. } if *motion == resume_motion_id)),
            "expected End for resume motion {resume_motion_id}, got: {writes_release:?}"
        );
        assert!(
            writes_release.iter().any(|w| matches!(w, Write::Play { .. })),
            "expected Play restarting live motion, got: {writes_release:?}"
        );
        assert!(session.keyframes_hold(home).is_none());
        drain_round(&mut session, home);
    }

    #[test]
    fn timelines_lookup_distinguishes_headed_elements_and_custom_names() {
        let src = r##"
routes nav
  home "/"

event client opened()

keyframes entrance
  "hero"
    0ms opacity=0
    500ms opacity=1
  "cta"
    0ms opacity=0.2
    800ms opacity=1

component App
  on opened
    begin

  action begin
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column id="home_col" width="100%" height="100%" animation="entrance 800ms linear"
      box id="hero" width=100 height=40 opacity=1
      box id="cta" width=100 height=40 opacity=1
"##;
        let built = build_empty(src, "opened");
        let (mut session, home) = start_session(&built, "opened");
        drain_round(&mut session, home);

        let (comp, hero_el, hero_eid) = live_element_id(&session, &built.names, home, "Home", "hero");
        let (_, cta_el, cta_eid) = live_element_id(&session, &built.names, home, "Home", "cta");

        // Whole artboard lookup finds the joined headed timeline targeting both `hero` and `cta`.
        let all = session
            .timelines_for(home, &TimelineQuery::new().component(comp))
            .expect("all timelines");
        assert_eq!(all.len(), 1, "expected 1 joined timeline on Home, got {all:?}");
        assert!(all[0].target_engine_ids.contains(&hero_eid));
        assert!(all[0].target_engine_ids.contains(&cta_eid));
        assert!((all[0].duration_secs - 0.8).abs() < 1e-3);

        // Element-specific lookup isolates hero vs cta targets.
        let hero_tls = session
            .timelines_for(home, &TimelineQuery::new().component(comp).element(hero_el))
            .expect("hero timelines");
        assert_eq!(hero_tls.len(), 1);
        assert_eq!(hero_tls[0].target_engine_ids, vec![hero_eid]);

        let cta_tls = session
            .timelines_for(home, &TimelineQuery::new().component(comp).element(cta_el))
            .expect("cta timelines");
        assert_eq!(cta_tls.len(), 1);
        assert_eq!(cta_tls[0].target_engine_ids, vec![cta_eid]);

        // Seeking only `cta` writes ONLY `cta_eid` (never `hero_eid`).
        let writes = session
            .seek_keyframes(home, &TimelineQuery::new().component(comp).element(cta_el), 0.4, true)
            .expect("seek cta");
        assert!(writes.iter().any(|w| matches!(w, Write::SetId { id, .. } if *id == cta_eid)));
        assert!(!writes.iter().any(|w| matches!(w, Write::SetId { id, .. } if *id == hero_eid)));

        // Non-finite time or unknown presentation errors cleanly.
        assert_eq!(
            session.seek_keyframes(home, &TimelineQuery::new(), f32::NAN, true),
            Err(ScrubError::InvalidTime)
        );
        let bogus = Presentation { journey: home.journey, instance: 9999 };
        assert_eq!(
            session.timelines_for(bogus, &TimelineQuery::new()),
            Err(ScrubError::UnknownInstance)
        );
    }

    #[test]
    fn seek_keyframes_respects_id_remap_after_adopt() {
        let src_v1 = r##"
routes nav
  home "/"

event client opened()

keyframes pulse
  0% opacity=0
  100% opacity=1

component App
  on opened
    begin

  action begin
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column id="home_col" width="100%" height="100%"
      box id="target" width=100 height=100 opacity=1 animation="pulse 1000ms linear infinite"
"##;
        let src_v2 = r##"
routes nav
  home "/"

event client opened()

keyframes pulse
  0% opacity=0
  100% opacity=1

component App
  on opened
    begin

  action begin
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column id="home_col" width="100%" height="100%"
      box id="banner" width=100 height=20
      box id="target" width=100 height=100 opacity=1 animation="pulse 1000ms linear infinite"
"##;
        let v1 = build_empty(src_v1, "opened");
        let v2 = build_empty(src_v2, "opened");
        let (mut session, home) = start_session(&v1, "opened");
        drain_round(&mut session, home);

        let (_, _, orig_target_eid) = live_element_id(&session, &v1.names, home, "Home", "target");

        let v2_names = v2.names;
        let pairs = vec![
            (element_key(&v1, "Home", "home_col"), {
                let c = component_by_name(&v2.plan, "Home");
                let o = v2_names.object(c, "home_col").unwrap();
                let (el, _) = v2.plan.made_object(c, o).unwrap();
                let start = v2.plan.tables().elements.partition_point(|r| r.component < c) as u32;
                ElementKey { component: c, element: el.0 - start }
            }),
            (element_key(&v1, "Home", "target"), {
                let c = component_by_name(&v2.plan, "Home");
                let o = v2_names.object(c, "target").unwrap();
                let (el, _) = v2.plan.made_object(c, o).unwrap();
                let start = v2.plan.tables().elements.partition_point(|r| r.component < c) as u32;
                ElementKey { component: c, element: el.0 - start }
            }),
        ];
        session.adopt(v2.plan, &pairs).expect("adopt");
        drain_round(&mut session, home);

        // Confirm `target` was remapped (machine ID != live engine ID).
        let (comp_v2, target_el_v2, remapped_eid) = live_element_id(&session, &v2_names, home, "Home", "target");
        assert_eq!(remapped_eid, orig_target_eid, "paired element must keep its live engine ID");
        let iv = session.device().alive.view.of(Instance(home.instance)).unwrap();
        let raw_machine_id = iv.state.as_ref().unwrap().made_with.unwrap()
            + session.plan().instance_place(target_el_v2).unwrap();
        assert_ne!(raw_machine_id, orig_target_eid, "target must be remapped after inserting banner");

        // Timeline lookup and seek must emit the live engine ID (`orig_target_eid`), never `raw_machine_id`!
        let tls = session
            .timelines_for(home, &TimelineQuery::new().component(comp_v2).element(target_el_v2))
            .expect("timelines after adopt");
        assert_eq!(tls.len(), 1);
        assert_eq!(tls[0].target_engine_ids, vec![orig_target_eid]);

        let writes = session
            .seek_keyframes(
                home,
                &TimelineQuery::new().component(comp_v2).element(target_el_v2),
                0.25,
                true,
            )
            .expect("seek after adopt");
        assert!(
            writes.iter().any(|w| matches!(
                w,
                Write::SetId { id, value: CommandValue::Number(v), .. }
                    if *id == orig_target_eid && (*v - 0.25).abs() < 1e-3
            )),
            "expected SetId on live engine ID {orig_target_eid}, got: {writes:?}"
        );
        assert!(
            !writes.iter().any(|w| matches!(w, Write::SetId { id, .. } if *id == raw_machine_id)),
            "must never leak raw machine ID {raw_machine_id}: {writes:?}"
        );

        // Seeking while paused and then adopting must NOT emit a duplicate End
        // for the already-paused motion, and must clear the hold cleanly.
        let paused_id = session.keyframes_hold(home).unwrap().paused_motions[0];
        let v3 = build_empty(src_v2, "opened");
        let cur_key = |id: &str| {
            let c = component_by_name(session.plan(), "Home");
            let o = v2_names.object(c, id).unwrap();
            let (el, _) = session.plan().made_object(c, o).unwrap();
            let start = session.plan().tables().elements.partition_point(|r| r.component < c) as u32;
            ElementKey { component: c, element: el.0 - start }
        };
        let pairs_23 = vec![
            (cur_key("home_col"), element_key(&v3, "Home", "home_col")),
            (cur_key("banner"), element_key(&v3, "Home", "banner")),
            (cur_key("target"), element_key(&v3, "Home", "target")),
        ];
        let adopt_writes = session.adopt(v3.plan, &pairs_23).expect("adopt while paused");
        assert!(
            !adopt_writes
                .iter()
                .any(|w| matches!(w, Write::End { motion, .. } if *motion == paused_id)),
            "must not double-End already paused motion {paused_id}: {adopt_writes:?}"
        );
        assert!(session.keyframes_hold(home).is_none());
    }

    #[test]
    fn seek_keyframes_handles_loop_pingpong_and_cubic_easing() {
        let src = r##"
routes nav
  home "/"

event client opened()

keyframes wave
  0% opacity=0
  100% opacity=1

component App
  on opened
    begin

  action begin
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column id="home_col" width="100%" height="100%"
      box id="looped" width=80 height=80 opacity=1 animation="wave 1000ms linear infinite"
      box id="pingpong" width=80 height=80 opacity=1 animation="wave 1000ms linear infinite alternate"
      box id="eased" width=80 height=80 opacity=1 animation="wave 1000ms ease-in"
"##;
        let built = build_empty(src, "opened");
        let (mut session, home) = start_session(&built, "opened");
        drain_round(&mut session, home);

        let (comp, looped_el, looped_eid) = live_element_id(&session, &built.names, home, "Home", "looped");
        let (_, ping_el, ping_eid) = live_element_id(&session, &built.names, home, "Home", "pingpong");
        let (_, eased_el, eased_eid) = live_element_id(&session, &built.names, home, "Home", "eased");

        // Loop wraps t = 1.25s -> 0.25s (opacity 0.25).
        let w_loop = session
            .seek_keyframes(home, &TimelineQuery::new().component(comp).element(looped_el), 1.25, true)
            .expect("seek looped");
        assert!(w_loop.iter().any(|w| matches!(
            w,
            Write::SetId { id, value: CommandValue::Number(v), .. }
                if *id == looped_eid && (*v - 0.25).abs() < 1e-3
        )), "expected looped opacity 0.25 at 1.25s, got: {w_loop:?}");

        // PingPong folds t = 1.25s -> 0.75s (opacity 0.75).
        let w_ping = session
            .seek_keyframes(home, &TimelineQuery::new().component(comp).element(ping_el), 1.25, true)
            .expect("seek pingpong");
        assert!(w_ping.iter().any(|w| matches!(
            w,
            Write::SetId { id, value: CommandValue::Number(v), .. }
                if *id == ping_eid && (*v - 0.75).abs() < 1e-3
        )), "expected pingpong opacity 0.75 at 1.25s, got: {w_ping:?}");

        // Cubic ease-in at t = 0.5s is strictly below linear 0.5 (cubic-bezier(0.42, 0, 1, 1) -> ~0.315).
        let w_eased = session
            .seek_keyframes(home, &TimelineQuery::new().component(comp).element(eased_el), 0.5, true)
            .expect("seek eased");
        let eased_val = w_eased
            .iter()
            .find_map(|w| match w {
                Write::SetId { id, value: CommandValue::Number(v), .. } if *id == eased_eid => Some(*v),
                _ => None,
            })
            .expect("eased opacity write");
        assert!(eased_val > 0.1 && eased_val < 0.45, "expected ease-in value < 0.45 at midpoint, got {eased_val}");
    }

    #[test]
    fn resume_looping_keyframes_preserves_full_loop_and_reuses_cached_def() {
        let src = r##"
routes nav
  home "/"

event client opened()

keyframes spin
  0% opacity=0
  100% opacity=1

component App
  on opened
    begin

  action begin
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column id="home_col" width="100%" height="100%"
      box id="spinner" width=80 height=80 opacity=1 animation="spin 1000ms linear infinite"
"##;
        let built = build_empty(src, "opened");
        let (mut session, home) = start_session(&built, "opened");
        drain_round(&mut session, home);

        let (comp, spinner_el, _) = live_element_id(&session, &built.names, home, "Home", "spinner");
        let q = TimelineQuery::new().component(comp).element(spinner_el);

        // Resume at t = 0.4s -> builds a 2-state StateMachine (`OneShot 400..1000` -> full `Loop 0..1000`)
        // so looping is NEVER permanently clipped to `[400, 1000]`.
        let w1 = session.seek_keyframes(home, &q, 0.4, false).expect("resume loop at 0.4s");
        assert!(
            w1.iter().any(|w| matches!(w, Write::Create { kind, .. } if *kind == super::STATE_MACHINE_TYPE_KEY)),
            "expected StateMachine wrapper for mid-cycle Loop resume, got: {w1:?}"
        );
        // Must contain a OneShot remainder (work_start=400) AND a full Loop (loop=1 without clipped work_start).
        let anim_creates: Vec<u64> = w1
            .iter()
            .filter_map(|w| match w {
                Write::Create { id, kind, .. } if *kind == super::LINEAR_ANIMATION_TYPE_KEY => Some(*id),
                _ => None,
            })
            .collect();
        assert_eq!(anim_creates.len(), 2, "expected remainder + full loop animations, got: {anim_creates:?}");
        let full_anim = anim_creates[1];
        assert!(
            w1.iter().any(|w| matches!(
                w,
                Write::SetId { id, property, value: CommandValue::Unsigned(1), .. }
                    if *id == full_anim && *property == super::LINEAR_ANIMATION_LOOP_VALUE_PROPERTY_KEY
            )),
            "expected full animation to have loop=Loop (1)"
        );
        assert!(
            !w1.iter().any(|w| matches!(
                w,
                Write::SetId { id, property, .. }
                    if *id == full_anim && *property == super::LINEAR_ANIMATION_WORK_START_PROPERTY_KEY
            )),
            "full loop animation must NOT have narrowed work_start"
        );
        drain_round(&mut session, home);

        // Pausing and resuming again at t = 0.4s reuses the cached definition (ZERO new Create commands!).
        session.seek_keyframes(home, &q, 0.4, true).expect("pause at 0.4s");
        drain_round(&mut session, home);
        let w2 = session.resume_keyframes(home, &q).expect("second resume at 0.4s");
        assert!(
            !w2.iter().any(|w| matches!(w, Write::Create { .. })),
            "resuming at same frame must hit scrub_defs cache with zero new Creates, got: {w2:?}"
        );
        // Also verify PingPong reverse-leg resume (t = 1.4s on 1.0s alternate -> local 0.6s moving backward):
        // remainder clip plays backward with negative speed on `[0, 600]` then transitions to full forward PingPong!
        let src_pp = r##"
routes nav
  home "/"

event client opened()

keyframes bounce
  0% opacity=0
  100% opacity=1

component App
  on opened
    begin

  action begin
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column id="home_col" width="100%" height="100%"
      box id="pp" width=80 height=80 opacity=1 animation="bounce 1000ms linear infinite alternate"
"##;
        let built_pp = build_empty(src_pp, "opened");
        let (mut s_pp, h_pp) = start_session(&built_pp, "opened");
        drain_round(&mut s_pp, h_pp);
        let (comp_pp, pp_el, _) = live_element_id(&s_pp, &built_pp.names, h_pp, "Home", "pp");
        let q_pp = TimelineQuery::new().component(comp_pp).element(pp_el);
        let w_pp = s_pp.seek_keyframes(h_pp, &q_pp, 1.4, false).expect("resume pingpong reverse leg");
        let pp_anims: Vec<u64> = w_pp
            .iter()
            .filter_map(|w| match w {
                Write::Create { id, kind, .. } if *kind == super::LINEAR_ANIMATION_TYPE_KEY => Some(*id),
                _ => None,
            })
            .collect();
        assert_eq!(pp_anims.len(), 2, "expected reverse remainder + full pingpong anims");
        let rem_pp = pp_anims[0];
        let full_pp = pp_anims[1];
        assert!(
            w_pp.iter().any(|w| matches!(
                w,
                Write::SetId { id, property, value: CommandValue::Number(spd), .. }
                    if *id == rem_pp && *property == super::LINEAR_ANIMATION_SPEED_PROPERTY_KEY && *spd < 0.0
            )),
            "expected negative speed on PingPong reverse-leg remainder clip"
        );
        assert!(
            w_pp.iter().any(|w| matches!(
                w,
                Write::SetId { id, property, value: CommandValue::Unsigned(600), .. }
                    if *id == rem_pp && *property == super::LINEAR_ANIMATION_WORK_END_PROPERTY_KEY
            )),
            "expected work_end=600ms on PingPong reverse-leg remainder clip"
        );
        assert!(
            w_pp.iter().any(|w| matches!(
                w,
                Write::SetId { id, property, value: CommandValue::Number(spd), .. }
                    if *id == full_pp && *property == super::LINEAR_ANIMATION_SPEED_PROPERTY_KEY && *spd > 0.0
            )),
            "expected positive speed on full PingPong clip after reverse leg reaches 0"
        );
    }

    #[test]
    fn alloc_surface_ids_guards_both_machine_and_engine_remap_bounds() {
        let src_v1 = r##"
routes nav
  home "/"

event client opened()

keyframes pulse
  0% opacity=0
  100% opacity=1

component App
  on opened
    begin

  action begin
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column id="home_col" width="100%" height="100%"
      box id="target" width=100 height=100 opacity=1 animation="pulse 1000ms linear infinite"
"##;
        let src_v2 = r##"
routes nav
  home "/"

event client opened()

keyframes pulse
  0% opacity=0
  100% opacity=1

component App
  on opened
    begin

  action begin
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column id="home_col" width="100%" height="100%"
      box id="b1" width=20 height=20
      box id="b2" width=20 height=20
      box id="b3" width=20 height=20
      box id="target" width=100 height=100 opacity=1 animation="pulse 1000ms linear infinite"
"##;
        let v1 = build_empty(src_v1, "opened");
        let v2 = build_empty(src_v2, "opened");
        let (mut session, home) = start_session(&v1, "opened");
        drain_round(&mut session, home);

        let pairs = vec![
            (element_key(&v1, "Home", "home_col"), element_key(&v2, "Home", "home_col")),
            (element_key(&v1, "Home", "target"), element_key(&v2, "Home", "target")),
        ];
        session.adopt(v2.plan, &pairs).expect("adopt");
        drain_round(&mut session, home);

        let (comp_v2, target_el_v2, _) = live_element_id(&session, &v2.names, home, "Home", "target");
        let q = TimelineQuery::new().component(comp_v2).element(target_el_v2);
        session.seek_keyframes(home, &q, 0.5, true).expect("seek paused");
        drain_round(&mut session, home);

        // Release hold allocates a new motion ID strictly above BOTH max_engine_id AND max_machine_id
        // so `to_engine(new_id) == new_id` and `to_machine(new_id) == new_id`!
        let rel = session.release_keyframes_hold(home).expect("release");
        let new_motion = rel
            .iter()
            .find_map(|w| match w {
                Write::Play { motion, .. } => Some(*motion),
                _ => None,
            })
            .expect("restarted motion");
        assert_eq!(session.to_engine_id(home.instance, new_motion), new_motion);
        assert_eq!(session.to_machine_id(home.instance, new_motion), new_motion);
    }

    #[test]
    fn heading_and_block_name_matching_rules() {
        assert!(super::matches_name_and_heading("entrance/hero", None, Some("entrance"), Some("hero")));
        assert!(super::matches_name_and_heading("entrance.hero", None, Some("entrance"), Some("hero")));
        assert!(super::matches_name_and_heading("hero", Some("entrance"), Some("entrance"), Some("hero")));
        assert!(!super::matches_name_and_heading("entrance/cta", None, Some("entrance"), Some("hero")));
        assert!(super::matches_name_and_heading("motion0", Some("timeline"), Some("timeline"), None));
    }

    #[test]
    fn ping_pong_exact_turnaround_peak_sets_reverse_half_and_resumes_backward() {
        let src = r##"
routes nav
  home "/"

event client opened()

keyframes bounce
  0% opacity=0
  100% opacity=1

component App
  on opened
    begin

  action begin
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column id="home_col" width="100%" height="100%"
      box id="target" width=100 height=100 opacity=1 animation="bounce 1000ms linear infinite alternate"
"##;
        let built = build_empty(src, "opened");
        let (mut session, home) = start_session(&built, "opened");
        drain_round(&mut session, home);

        let (comp, target_el, _) = live_element_id(&session, &built.names, home, "Home", "target");
        let q = TimelineQuery::new().component(comp).element(target_el);

        // Seek & resume at exact turnaround peak `t = 1.0` (`offset == span`):
        // must set `reverse_half = true` so the remainder clip plays backward
        // (negative speed) from `end_frame` down to `start_frame` (`UNIV-8388`).
        let writes = session.seek_keyframes(home, &q, 1.0, false).expect("seek turnaround");
        let has_negative_speed = writes.iter().any(|w| {
            matches!(
                w,
                Write::SetId { property, value: CommandValue::Number(spd), .. }
                    if *property == super::LINEAR_ANIMATION_SPEED_PROPERTY_KEY && *spd < 0.0
            )
        });
        assert!(
            has_negative_speed,
            "resuming PingPong at exact turnaround peak t=1.0 must emit negative-speed remainder clip, got: {writes:?}"
        );
    }

    #[test]
    fn scrub_defs_cache_isolates_multiple_nested_component_copies_by_engine_path() {
        // 1. Verify `ScrubDefKey` distinguishes different nested artboard `engine_path`s
        //    so two nested copies on distinct artboards of one page never collide (`UNIV-8388`).
        let src_key = super::TimelineSource::Motion {
            motion: primer_plan::MotionId(0),
            part_index: 0,
        };
        let path_a = vec![nux_machine::Step {
            region: primer_plan::RegionId(1),
            key: nux_machine::Key::Row(primer_plan::Value::text("row-a")),
        }];
        let path_b = vec![nux_machine::Step {
            region: primer_plan::RegionId(1),
            key: nux_machine::Key::Row(primer_plan::Value::text("row-b")),
        }];
        let key_a = super::ScrubDefKey::new(&path_a, src_key, super::TimelineTarget::Artboard, 30, false);
        let key_b = super::ScrubDefKey::new(&path_b, src_key, super::TimelineTarget::Artboard, 30, false);
        let key_root = super::ScrubDefKey::new(&[], src_key, super::TimelineTarget::Artboard, 30, false);
        assert_ne!(key_a, key_b, "distinct nested artboard engine_paths must not collide in scrub_defs");
        assert_ne!(key_a, key_root, "nested artboard engine_path must not collide with root artboard");

        // 2. Verify two live nested copies on a running page both get `Write::Play`
        //    targeting their respective distinct elements, and re-seeking hits cache cleanly.
        let src = r##"
routes nav
  home "/"

event client opened()

keyframes pulse
  0% opacity=0
  100% opacity=1

component App
  on opened
    begin

  action begin
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home

component Card
  view
    box id="card_box" width=80 height=80 opacity=1 animation="pulse 1000ms linear infinite"

component Home
  view
    column id="home_col" width="100%" height="100%"
      Card
      Card
"##;
        let built = build_empty(src, "opened");
        let (mut session, home) = start_session(&built, "opened");
        drain_round(&mut session, home);

        let q = TimelineQuery::new();
        let w1 = session.seek_keyframes(home, &q, 0.5, false).expect("first seek resume");

        let plays1: Vec<&[Option<nux_machine::ObjectRef>]> = w1
            .iter()
            .filter_map(|w| match w {
                Write::Play { targets, .. } => Some(targets.as_slice()),
                _ => None,
            })
            .collect();
        assert_eq!(plays1.len(), 2, "expected 2 Play writes for 2 nested Card copies, got: {plays1:?}");
        assert_ne!(plays1[0], plays1[1], "nested Card copies must target distinct box objects");

        // Seeking again to the exact same frame must hit the cache for BOTH nested copies
        // with zero new `Write::Create` commands!
        let w2 = session.seek_keyframes(home, &q, 0.5, false).expect("second seek resume");
        let creates2 = w2.iter().filter(|w| matches!(w, Write::Create { .. })).count();
        assert_eq!(
            creates2, 0,
            "second seek at same frame should hit scrub_defs cache for both nested copies with zero new Creates"
        );
    }

    #[test]
    fn scrub_resolves_authored_block_name_opens_haptic_only_and_resumes_mixed_from_nonzero_seek() {
        let src = r##"
routes nav
  home "/"

event client opened()

keyframes coin_drop
  haptic
    0ms duration=20ms intensity=0.7
    300ms duration=30ms intensity=0.9

keyframes shimmer
  0ms opacity=0
  600ms opacity=1
  haptic
    100ms duration=25ms intensity=0.6
    400ms duration=40ms intensity=0.85

component App
  on opened
    begin

  action begin
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column id="home_col" width="100%" height="100%"
      box id="coin" width=60 height=60 animation="coin_drop"
      box id="card" width=80 height=80 opacity=1 animation="shimmer"
"##;
        let built = build_empty(src, "opened");
        let (mut session, home) = start_session(&built, "opened");
        drain_round(&mut session, home);

        // 1. Authored block name `"coin_drop"` resolves onto compiled `motion0`,
        //    opens a haptic-only timeline without `ScrubError::NoLiveTargets`,
        //    and holds silently while paused (no `Write::Play`).
        let q_coin = TimelineQuery::new().name("coin_drop");
        let paused_writes = session
            .seek_keyframes(home, &q_coin, 0.15, true)
            .expect("haptic-only coin_drop seek must succeed by authored block name");
        assert!(
            !paused_writes.iter().any(|w| matches!(w, Write::Play { .. })),
            "paused seek on haptic-only timeline must hold silently without Write::Play: {paused_writes:?}"
        );

        // 2. Resuming mixed visual+haptic `"shimmer"` from nonzero `t = 0.2s`
        //    reconstructs `KeyFrameHaptic` (60010) with durationMs (60055) and intensity (60056)
        //    for the remaining pulse at 400ms and plays it.
        let q_shimmer = TimelineQuery::new().name("shimmer");
        let resume_writes = session
            .seek_keyframes(home, &q_shimmer, 0.2, false)
            .expect("nonzero seek resume on mixed shimmer timeline must succeed");
        let has_play = resume_writes.iter().any(|w| matches!(w, Write::Play { .. }));
        assert!(has_play, "expected Write::Play on nonzero seek resume: {resume_writes:?}");
        let haptic_kf_ids: Vec<u64> = resume_writes
            .iter()
            .filter_map(|w| match w {
                Write::Create { id, kind, .. } if *kind == primer_plan::KEYFRAME_HAPTIC_TYPE_KEY => {
                    Some(*id)
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            haptic_kf_ids.len(),
            2,
            "nonzero seek resume must emit both KeyFrameHaptic (60010) records: {resume_writes:?}"
        );
        let second_kf_id = haptic_kf_ids[1];
        let has_dur = resume_writes.iter().any(|w| {
            matches!(
                w,
                Write::SetId { id, property, value: CommandValue::Unsigned(40), .. }
                    if *id == second_kf_id && *property == primer_plan::KEYFRAME_HAPTIC_DURATION_MS_KEY
            )
        });
        let has_int = resume_writes.iter().any(|w| {
            matches!(
                w,
                Write::SetId { id, property, value: CommandValue::Number(v), .. }
                    if *id == second_kf_id
                        && *property == primer_plan::KEYFRAME_HAPTIC_INTENSITY_KEY
                        && (*v - 0.85).abs() < 1e-4
            )
        });
        assert!(has_dur, "resumed KeyFrameHaptic missing durationMs=40: {resume_writes:?}");
        assert!(has_int, "resumed KeyFrameHaptic missing intensity=0.85: {resume_writes:?}");
    }
}
