//! An element's animation in the engine's records: the timelines of the
//! `keyframes` block its `animation=` plays, and one layer of its
//! artboard's machine that plays them.
//!
//! **Timelines.** A frame a millisecond, or, for a block with `fps=`, a
//! frame of its rate: its keys on its own whole frames, unstretched, and
//! the timeline played at the speed that makes one play last the duration
//! `animation=` writes, so 12 frames a second played half again as fast
//! shows 18 drawings a second; with `quantize=true` each drawing holds to
//! the next frame ([`crate::checked::Animation::frames`]). The rest of
//! this paragraph says a block with no `fps=`. Each property a block keys is
//! keyed in each record it lands in, as the look writes it there
//! ([`look::PROPERTIES`]), with the one conversion a written value takes
//! ([`ValueKind::written`]): a frame of a block in percents is at that
//! share of the animation's duration, and one of a block in times is at
//! its time, stretched evenly to the duration `animation=` writes. Where a
//! block leaves a property out of its first or last frame, that frame
//! holds the element's resting value, read back from the records the scene
//! wrote for the element; one worked out as the view runs is refused
//! where the plan is written ([`look::resting`],
//! `keyframes.missing_frame`). Each key eases to the next along its
//! frame's curve, or the animation's, `ease` when none is written, and a
//! curve that passes a bound of the property's range is held at the bound
//! while it would pass it, as CSS holds it ([`bound`]); a block's work
//! area is the timeline's.
//!
//! **The layer.** Entered when the artboard is shown: a timeline that
//! keys nothing for the delay, then the animation. `infinite` plays it
//! again forever, and `infinite alternate` plays every second time
//! backward. One that plays once then puts back the element's own values,
//! one frame long, and holds still, so a component at rest asks the engine
//! for no frames. An artboard with an animation has a machine, as one with
//! a press has ([`Emit::listeners`]).
//!
//! **Its end.** An element with `animationend=` has an event of the
//! artboard's own, named for its object ([`ended_event`]), which its layer
//! fires as it reaches the state it holds still in, once its own values
//! are back. The plan's `engine_events` row of that name runs the action
//! ([`super::view`]), and the scene driver hears the event by it.
//!
//! **Its cue.** An element with `animationcue=` has a second event of the
//! artboard's own ([`cued_event`]), and the timeline it plays keys that
//! event's trigger with one callback key at the frame its block's cue
//! falls on in one play. The engine fires the event each time a play
//! passes that frame, so once for an animation that plays once and on
//! every play of one with `infinite`, and it is heard as the end is.
//!
//! **Bounded.** Each key and record is charged as it is made, and the
//! block's frames are walked once for each property they key.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use primer_plan::{ArmId, ComponentId, ObjectId, Value};
use primer_plan::property::{FilterPart, ShadowPart, ValueKind};
use crate::emit::scene_addresses::{ObjectAddress, Target};
use crate::emit::animation_graph::{
    AnimationGraphSnapshot, BlendAnimation1D, BlendAnimationDirect, BlendValueSource, ExitTimeMode, KeyFrame, KeyFrameElasticEasing, KeyFrameInterpolation, KeyedObject, KeyedProperty,
    KeyedPropertyMixBehavior, KeyedPropertyValueType, LayerState, LinearAnimation, ObjectDependency, OrderableRuntimeObject, RuntimeObjectRecord, RuntimePropertyValue as V, StateFireAction,
    StateFireOccurs, StateMachine, StateMachineInput, StateMachineLayer, StateTransition, StateTransitionCondition, TransitionComparator, build_animation_graph_runtime_objects, order_runtime_objects,
};
use rive_compiler_svg::stored_f32 as stored;

use super::{
    Board, Drawn, GraphicsDrawn, OriginNodes, PartRecords, PendingFollow, PendingFollowPart, PendingFollowRef, PendingMotion, PendingMotionPart, PendingMotionTarget, Texted, Viewed, element, property,
};
use crate::emit::bound;
use crate::check::meter::Meter;
use crate::checked::{
    LAST_FRAME, Animation, AnimatorDecl, Curve, DashPattern, ElementDecl, FollowAxis, FollowRangeUnit, FrameDecl, GraphicsKeyJoin, GraphicsKeyTarget, GraphicsKeyValue, KeyValue, Keyed, KeyedOrigin, KeyedPaint, KeyframesDecl, Mark, MoveFrom,
    OriginKey, Scene3dInputKind, ShaderInputKind, ShapeDash, ShapePaint, Svg, SvgMoved, SvgPart, SymbolContour, SymbolVertex, TagDecl, TagJoin, TagValue, ViewNode, alpha, faded,
};
use crate::syntax::Span;
use crate::words;
use crate::emit::look::{self, Inherits, Keys, Record, Resting};
use crate::emit::{Cx, Emit, Gen, Stop};
use crate::refusals::{self as ids, Remedy, Written};

/// The timeline a layer holds still on once its animation has played
/// once: it keys nothing and lasts no time.
const STILL: &str = "motion.still";

/// The timeline of an `animator` state that plays nothing, by its id: it
/// keys nothing, so the engine holds each element as it is while the
/// layer is in the state. The engine asks for a frame only while a state's
/// timeline has time left, and takes one move from a state each time it
/// steps, so with no animation, or one of no length, a move from the state
/// that already holds as the layer arrives would wait until something
/// else woke the player. This one lasts 50ms: longer than the time a step
/// carries into the state past another state's exit time at 20 frames a
/// second or more, so the engine steps again and takes such a move, as it
/// does from a short state that plays a block. A move from it is written
/// as from any state.
/// How long [`still_timeline`] lasts, in milliseconds.
const STILL_STATE_MS: f32 = 50.0;

fn still_timeline(id: &str) -> LinearAnimation {
    LinearAnimation {
        id: id.to_owned(),
        name: Some(id.to_owned()),
        artboard_id: None,
        fps: 1000.0,
        duration: STILL_STATE_MS,
        speed: 1.0,
        loop_value: 0,
        enable_work_area: None,
        work_start: None,
        work_end: None,
        quantize: None,
        keyed_objects: Vec::new(),
    }
}

/// The name of the event the layer of `object`'s animation fires when it
/// ends, which its `engine_events` row is heard by: unique in the
/// component, as one object has one animation, and no name an author
/// writes, as it holds a space.
pub(in crate::emit) fn ended_event(object: ObjectId) -> String {
    format!("{} {}", crate::words::ANIMATIONEND, object.0)
}

/// The name of the event `object`'s timeline fires at its block's cue,
/// which its `engine_events` row is heard by: unique in the component as
/// [`ended_event`] is, and no name an author writes.
pub(in crate::emit) fn cued_event(object: ObjectId) -> String {
    format!("{} {}", crate::words::ANIMATIONCUE, object.0)
}

/// The name of the event a `PropertyTransition` fires when it settles
/// (`transitionend=`), unique within the component.
pub(in crate::emit) fn transition_ended_event(object: ObjectId) -> String {
    format!("{} {}", crate::words::TRANSITIONEND, object.0)
}

/// An animation's cue, as its element hears it: the frame of one play it
/// falls on, the name of the event fired there ([`cued_event`]), and once
/// written, that event's local id ([`Emit::ending_events`]).
struct Cued {
    at: f32,
    event: String,
    fired: Option<u32>,
}

/// How far through the state it leaves a move's `exit-time=` waits, in
/// that state's own playback: a percent of one play as is, or a time in
/// the state's timeline. A state's timeline plays `speed` times faster
/// than real time (a block with `fps=` whose duration is written
/// differently), and the engine counts the time a state has played in
/// its timeline's time, so a time written in real time is scaled by
/// `speed`, then held at the last frame a scene writes. A time or a
/// percent past one play counts across plays, as a CSS animation's time
/// does: the engine wraps only an exit time within one play to the play
/// a looping state is in (`StateTransition::allowed`).
fn exit_in_play(mark: Mark, speed: f32) -> (f32, ExitTimeMode) {
    match mark {
        Mark::Percent(percent) => ((percent / 100.0) as f32, ExitTimeMode::Normalized),
        Mark::Time(ms) => ((ms * f64::from(speed)).min(LAST_FRAME) as f32 / 1000.0, ExitTimeMode::Seconds),
    }
}

/// The name of the event a state of the component's `animator` fires each
/// time it starts, which its `engine_events` row is heard by: the state by
/// its layer's place and its own, and no name an author writes, as it
/// holds a space.
pub(in crate::emit) fn state_event(layer: usize, state: usize) -> String {
    format!("{} {layer}.{state}", crate::words::STATE_ACTION)
}

/// The name of the machine's input a move of the `animator` with `when=`
/// waits on, by the move's place in [`crate::checked::AnimatorDecl::moves`]:
/// the plan writes its condition to it, and the move's transition reads
/// it. No name an author writes, as it holds a space.
pub(in crate::emit) fn move_input(place: usize) -> String {
    format!("{} {place}", crate::words::MOVE_WHEN)
}

/// The name of the machine's number input driving a 1D blend state (`blend ... by=`).
pub(in crate::emit) fn blend_input(layer: usize, state: usize) -> String {
    format!("{} {layer}.{state}", crate::words::BLEND)
}

/// The name of the machine's number input driving a direct-mix entry's weight (`mix`).
pub(in crate::emit) fn mix_input(layer: usize, state: usize, entry: usize) -> String {
    format!("{} {layer}.{state}.{entry}", crate::words::MIX)
}

/// The name of the machine's number input driving a layer's mix (`layer ... mix=`).
pub(in crate::emit) fn layer_mix_input(layer: usize) -> String {
    format!("{} {layer}", crate::words::LAYER)
}

const TYPE_STATE_MACHINE_LAYER: u16 = 57;
const TYPE_STATE_MACHINE_TRIGGER: u16 = 58;
const PROP_BLEND_ANIMATION_ID: u16 = 165;
const PROP_SM_LAYER_BLEND_MODE: u16 = 60052;
const PROP_SM_LAYER_MIX_VALUE: u16 = 60053;
const PROP_SM_LAYER_MIX_INPUT_ID: u16 = 60054;

/// One compiled haptic pulse on a motion's timeline.
#[derive(Debug, Clone, Copy)]
pub(super) struct HapticBeat {
    frame: f32,
    duration_ms: u32,
    intensity: f32,
}

/// Convert a `keyframes` block's optional `haptic` track into timeline-frame beats.
///
/// Computes `block.length()` once (O(N)) and coalesces coincident quantized frames
/// (newest wins, matching [`landed`]) so low-FPS or densely timed pulses never
/// produce duplicate integer frame keys downstream.
fn haptic_beats(meter: &Meter, animation: &Animation, block: &KeyframesDecl) -> Vec<HapticBeat> {
    let Some(track) = &block.haptic else {
        return Vec::new();
    };
    if track.pulses.is_empty() {
        return Vec::new();
    }
    if block.timed && !meter.charge(block.headings.len().saturating_add(track.pulses.len())) {
        return Vec::new();
    }
    let length = block.length();
    let mut beats: Vec<HapticBeat> = Vec::new();
    for pulse in meter.each(track.pulses.iter()) {
        let beat = HapticBeat {
            frame: animation.key_with_length(block, length, pulse.at),
            duration_ms: pulse.duration_ms,
            intensity: pulse.intensity,
        };
        match beats.last_mut() {
            Some(last) if last.frame == beat.frame => *last = beat,
            _ => beats.push(beat),
        }
    }
    beats
}

/// Build the `KeyedProperty` for a timeline's `KeyFrameHaptic` track (`property_key = 0`).
///
/// Coalesces any coincident rounded integer frames (newest wins) so the emitted
/// `KeyFrameHaptic` list always satisfies the animation graph's unique-frame invariant.
fn haptic_keyed_property(meter: &Meter, id_prefix: &str, beats: &[HapticBeat]) -> KeyedProperty {
    let id = format!("{id_prefix}.haptic");
    let mut resolved: Vec<(u32, f32, u32, f32)> = Vec::new();
    for beat in meter.each(beats) {
        let frame_f = f64::from(beat.frame).round().clamp(0.0, 4_294_967_040.0) as f32;
        let frame_u32 = frame_f as u32;
        match resolved.last_mut() {
            Some(last) if last.0 == frame_u32 => *last = (frame_u32, frame_f, beat.duration_ms, beat.intensity),
            _ => resolved.push((frame_u32, frame_f, beat.duration_ms, beat.intensity)),
        }
    }
    let mut key_frames = Vec::with_capacity(resolved.len());
    for (nth, (_, frame_f, duration_ms, intensity)) in meter.each(resolved.into_iter().enumerate()) {
        key_frames.push(KeyFrame::haptic(format!("{id}.{nth}"), frame_f, duration_ms, intensity));
    }
    KeyedProperty {
        id,
        property_key: 0,
        value_type: KeyedPropertyValueType::Haptic,
        mix_behavior: KeyedPropertyMixBehavior::Discrete,
        key_frames,
    }
}

/// One element's animation, as its element is drawn: written once the
/// artboard's fade and steps are ([`Emit::motions`]).
pub(super) struct Motion<'p> {
    /// The animation it is ([`Animation::clock`]).
    clock: usize,
    /// Whether it keys an element a heading of the block names, which
    /// plays on the clock of the element that plays the block: its tracks
    /// are that element's motion's ([`Emit::motions`]).
    joined: bool,
    /// Authored `keyframes` block name (set on `!joined` player motions so
    /// `build_command_time_motion` preserves block-name resolution in `scrub.rs`).
    authored_block: Option<String>,
    /// How long one play lasts, in frames.
    duration: f32,
    /// How long it waits before its first play, in frames.
    delay: f32,
    infinite: bool,
    alternate: bool,
    /// The part of the timeline that plays, in frames.
    work: Option<(f32, f32)>,
    /// Its frames a second: 1000, or its block's `fps=`.
    fps: f32,
    /// How much faster than its frames one play runs, so that it lasts
    /// the duration `animation=` writes: 1 for a block with no `fps=`,
    /// whose keys are stretched instead.
    speed: f32,
    /// `quantize=true`: each drawing holds until the next whole frame.
    quantize: bool,
    tracks: Vec<Track<'p>>,
    /// Compiled `KeyFrameHaptic` pulses on this motion's timeline (player only).
    haptics: Vec<HapticBeat>,
    /// Explicit owner node whose visibility gates `haptics` (player element node).
    haptic_owner: Option<Aimed>,
    /// With `animationend=`, the name of the event it fires when it ends
    /// ([`ended_event`]), and once written, that event's local id
    /// ([`Emit::ending_events`]).
    ends: Option<(String, Option<u32>)>,
    /// With `animationcue=`, its block's cue ([`Cued`]).
    cue: Option<Cued>,
    /// The state of the component's `animator` that plays it, by its
    /// layer and place ([`Animation::state`]): its tracks are that state's
    /// timeline's.
    state: Option<(usize, usize)>,
    /// With `animation-timeline=`, the scroll source and range this
    /// animation follows instead of playing in a state machine layer.
    follow: Option<FollowLink>,
    /// Enclosing created arm when the element playing this motion is made by
    /// command (`None` for instance-level or scene-file motions).
    made_arm: Option<ArmId>,
    /// Whether the element playing this motion is made by command.
    made_player: bool,
}

impl Motion<'_> {
    /// Whether any track or haptic owner of this motion targets a command-made object.
    pub(super) fn uses_made(&self) -> bool {
        matches!(self.haptic_owner, Some(Aimed::Made { .. }))
            || self.tracks.iter().any(|track| matches!(track.object, Aimed::Made { .. })) // unmetered: bounded by track count
    }

    /// Whether this motion belongs to an `animator` state and targets a
    /// command-made object.
    pub(super) fn is_command_state(&self) -> bool {
        self.state.is_some() && (self.made_player || self.uses_made())
    }
}

/// One scroll-followed animation's link metadata and its `AnimationFollow`
/// record's local id once written ([`Emit::follow_records`]).
struct FollowLink {
    source: Span,
    axis: FollowAxis,
    unit: FollowRangeUnit,
    range_start: f32,
    range_end: f32,
    record: Option<u32>,
}

/// One property of one record an animation keys.
struct Track<'p> {
    /// The element whose animation this is. The scene does not read it;
    /// it is kept for the route that plays a motion on an element created
    /// by command, which finds the element's tracks by it.
    #[allow(dead_code)]
    element: &'p ElementDecl,
    object: Aimed,
    key: u16,
    /// Its keys, earliest first: the frame, the value and the curve to
    /// the next, each eased segment of a number held at the bounds of the
    /// record's range ([`bounded`]).
    keys: Vec<(f32, V, KeyFrameInterpolation)>,
    /// The element's own value, put back once an animation that plays once
    /// has played; none for one that plays forever, which never ends.
    own: Option<V>,
}

/// A box's own `visibility` ([`Emit::veiled`]): the one it gives, written
/// out, and the animation that keys it.
#[derive(Default)]
pub(super) struct Veil<'p> {
    /// Whether the `visibility` it gives is `hidden`; none where it gives
    /// none and takes the one above it.
    pub(super) given: Option<bool>,
    pub(super) keyed: Vec<VeilKeyed<'p>>,
}

/// An animation that keys a box's `visibility`: a range on its heading,
/// outside which it is hidden, and its keys of `visibility`, inside it.
pub(super) struct VeilKeyed<'p> {
    element: &'p ElementDecl,
    /// Its clock ([`Animation::clock`]), and the name of its block.
    clock: usize,
    block: &'p str,
    /// Where its `animation=` is written, refused there.
    at: (crate::checked::FileId, crate::syntax::Span),
    infinite: bool,
    /// The `animator` state that plays it, if any ([`Animation::state`]).
    state: Option<(usize, usize)>,
    /// The frames its range starts and ends at, if any.
    from: Option<f32>,
    to: Option<f32>,
    /// Its keys of `visibility`, each at its frame and whether it is
    /// `hidden`, earliest first.
    keys: Vec<(f32, bool)>,
    /// Whether this visibility keying comes from an `-primer-exit-animation=`
    /// (inherited only along `MadeAt::Under` on the leaving root) rather than
    /// a regular or animator animation.
    is_exit: bool,
}

/// One box's `visibility` as an animation keys it, once its range, its
/// keys and the value above it are put together ([`Emit::veiled`]).
struct Veiled<'p> {
    element: &'p ElementDecl,
    clock: usize,
    block: &'p str,
    infinite: bool,
    state: Option<(usize, usize)>,
    /// Whether it is hidden from each frame on, the first at frame 0,
    /// each held to the next.
    holds: Vec<(f32, bool)>,
    is_exit: bool,
}

impl Veiled<'_> {
    /// Whether it is hidden at `frame`.
    fn at(&self, frame: f32) -> bool {
        self.holds.iter().take_while(|(at, _)| *at <= frame).last().is_some_and(|(_, hidden)| *hidden) // unmetered: charged as each hold was made
    }
}

/// Whether a box `own` keys is hidden from each frame on, as
/// [`Emit::veiled`] says: hidden outside its range; inside it, its last
/// key at or before the frame, else `above`'s value then, a box above it
/// keyed on the same clock, else `resting`. Each change once, the first
/// at frame 0.
fn veil_holds(meter: &Meter, own: &VeilKeyed<'_>, resting: bool, above: Option<&Veiled<'_>>) -> Vec<(f32, bool)> {
    let mut frames: Vec<f32> = vec![0.0];
    frames.extend(own.from);
    frames.extend(own.to);
    frames.extend(meter.each(&own.keys).map(|(frame, _)| *frame));
    if let Some(above) = above {
        frames.extend(meter.each(&above.holds).map(|(frame, _)| *frame));
    }
    meter.charge(frames.len());
    frames.sort_by(f32::total_cmp); // unmetered: charged above
    frames.dedup();
    let mut holds: Vec<(f32, bool)> = Vec::new();
    for frame in meter.each(frames) {
        let outside = own.from.is_some_and(|from| frame < from) || own.to.is_some_and(|to| frame >= to);
        let hidden = outside
            || match meter.each(&own.keys).filter(|(at, _)| *at <= frame).last() {
                Some((_, hidden)) => *hidden,
                None => above.map_or(resting, |above| above.at(frame)),
            };
        if holds.last().is_none_or(|(_, last)| *last != hidden) {
            holds.push((frame, hidden));
        }
    }
    holds
}

/// Whether `value`, a `visibility` written out, is `hidden`.
pub(super) fn hides(value: &Value) -> bool {
    matches!(value, Value::Text(text) if text.as_str() == "hidden")
}

/// The record a track keys: a scene-file local id, a layout style found by
/// its box once every box's is written, or an object of an element made by
/// command (`board.made[made]`, object `position`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Aimed {
    Record(u32),
    StyleOf(u32),
    Made { made: usize, position: u32 },
}

/// Each property `frames` key, in the order first keyed, with the first
/// and last of the frames that key it.
fn keyed<'b>(meter: &Meter, frames: &'b [FrameDecl]) -> Vec<(&'b str, f64, f64)> {
    let mut found: Vec<(&'b str, f64, f64)> = Vec::new();
    for frame in meter.each(frames) {
        for key in meter.each(&frame.keys) {
            meter.charge(found.len());
            match found.iter_mut().find(|(name, _, _)| *name == key.property) { // unmetered: charged above
                Some((_, first, last)) => {
                    *first = first.min(frame.at);
                    *last = last.max(frame.at);
                }
                None => found.push((key.property.as_str(), frame.at, frame.at)),
            }
        }
    }
    found
}

/// Whether `value`, a length written out, is a percent (`Some(true)`) or
/// points (`Some(false)`) that is not 0; `None` for 0, which is both.
fn unit(value: &Value) -> Option<bool> {
    match value {
        Value::Number(number) => (number.get() != 0.0).then_some(false),
        Value::Text(text) => {
            let percent = text.strip_suffix(primer_plan::property::words::PERCENT)?.parse::<f64>().ok()?;
            (percent != 0.0).then_some(true)
        }
        _ => None,
    }
}

/// One animation of an `svg`'s drawing (UNIV-7827): its element, the `svg`
/// or a part, and the part's node; the event it fires when it ends; and
/// the paints it keys on the shapes that take them.
struct PartMotion<'p> {
    element: &'p ElementDecl,
    animation: &'p Animation,
    part: Option<(&'p SvgPart, u32)>,
    ends: Option<(String, Option<u32>)>,
    cue: Option<Cued>,
    paints: &'p [KeyedPaint],
    /// Whether it is one the part joins, on the clock of the `svg` or the
    /// part that plays it ([`Motion::joined`]).
    joined: bool,
}

/// A handle's angles across a keyed `d`'s frames (UNIV-7802), `lengths`
/// its lengths there, each eased to the next the short way round: an angle
/// where the handle has no length is the nearest one where it has, before
/// it or else after it, so a handle that grows from nothing grows straight
/// out; then each is moved by whole turns to within half a turn of the one
/// before. Each frame is gone over a fixed number of times.
fn turned(meter: &Meter, angles: Vec<f64>, lengths: &[f64]) -> Vec<f64> {
    let has = |at: usize| lengths.get(at).is_some_and(|length| length.abs() > f64::EPSILON);
    // The first angle where the handle has a length, which a frame before
    // any takes.
    let first = meter.each(0..angles.len()).find(|&at| has(at)).and_then(|at| angles.get(at).copied());
    let mut filled = angles.clone(); // unmetered: one for each frame, charged as they were found
    let mut near = first;
    for (at, slot) in meter.each(filled.iter_mut().enumerate()) {
        if has(at) {
            near = Some(*slot);
        } else if let Some(angle) = near {
            *slot = angle;
        }
    }
    let (half, whole) = (std::f64::consts::PI, std::f64::consts::TAU);
    let mut before: Option<f64> = None;
    for slot in meter.each(&mut filled) {
        if let Some(before) = before {
            let mut angle = before + (*slot - before).rem_euclid(whole);
            if angle - before > half {
                angle -= whole;
            }
            *slot = angle;
        }
        before = Some(*slot);
    }
    filled
}

/// `written`, keys at their frames, landed a frame a millisecond: keys
/// less than one apart land on one frame, and the later holds it, the
/// value the property jumps to there.
fn landed<T>(meter: &Meter, written: Vec<(f32, T, Curve)>) -> Vec<(f32, T, Curve)> {
    let mut landed: Vec<(f32, T, Curve)> = Vec::new();
    for key in meter.each(written) {
        match landed.last_mut() {
            Some(last) if last.0 == key.0 => *last = key,
            _ => landed.push(key),
        }
    }
    landed
}

/// `keys`, each with whether it is a paint's `none`, as the engine plays
/// them: a paint does not ease to or from `none` but flips where its
/// curve reaches halfway, as CSS's discrete step does (UNIV-7827, D4),
/// held at the one value before and at the other after. A curve that
/// passes halfway more than once, as `cubic-bezier(0, 2, 1, -1)` does,
/// flips at each pass ([`halfways`]).
fn flipped(meter: &Meter, keys: Vec<(f32, V, Curve, bool)>) -> Vec<(f32, V, Curve)> {
    let mut played: Vec<(f32, V, Curve)> = Vec::new();
    let mut keys = meter.each(keys).peekable();
    while let Some((at, value, curve, none)) = keys.next() {
        match keys.peek() {
            Some((next, after, _, next_none)) if none != *next_none => {
                let passes = halfways(curve);
                meter.charge(passes.len());
                played.push((at, value.clone(), Curve::Hold));
                // unmetered: three passes at most, charged above
                for (pass, along) in passes.into_iter().enumerate() {
                    let now = if pass % 2 == 0 { after.clone() } else { value.clone() };
                    // On the nearest whole frame, as the scene keys only
                    // those; a frame is a millisecond, far finer than one
                    // drawn.
                    let flip = (f64::from(at) + f64::from(next - at) * f64::from(along)).round() as f32;
                    played.push((flip, now, Curve::Hold));
                }
            }
            _ => played.push((at, value, curve)),
        }
    }
    landed(meter, played)
}

/// Where along a key's span, from 0 to 1, `curve` passes halfway from its
/// value to the next, in order: where CSS flips a value that does not
/// ease, to the next value at the first pass, back at the second, and on
/// at the third. A cubic curve's progress is cut where it turns, at most
/// twice, and each piece that passes halfway is searched by halving the
/// curve's parameter forty times, far finer than a frame.
fn halfways(curve: Curve) -> Vec<f32> {
    match curve {
        Curve::Linear => vec![0.5],
        // `step-end` holds its value to the next key.
        Curve::Hold => vec![1.0],
        Curve::SpringBounce(_) => vec![0.5],
        Curve::Cubic { x1, y1, x2, y2 } => {
            let along = |p1: f64, p2: f64, u: f64| 3.0 * (1.0 - u) * (1.0 - u) * u * p1 + 3.0 * (1.0 - u) * u * u * p2 + u * u * u;
            let (x1, y1, x2, y2) = (f64::from(x1), f64::from(y1), f64::from(x2), f64::from(y2));
            let past = |u: f64| along(y1, y2, u) >= 0.5;
            // Progress is a·u³ + b·u² + c·u; it turns where 3a·u² + 2b·u + c
            // is 0.
            let (a, b, c) = (1.0 - 3.0 * y2 + 3.0 * y1, 3.0 * y2 - 6.0 * y1, 3.0 * y1);
            let mut cuts = vec![0.0_f64];
            let (qa, qb, qc) = (3.0 * a, 2.0 * b, c);
            let turns: Vec<f64> = if qa.abs() < 1e-12 {
                if qb.abs() < 1e-12 { Vec::new() } else { vec![-qc / qb] }
            } else {
                let disc = qb * qb - 4.0 * qa * qc;
                if disc < 0.0 { Vec::new() } else { vec![(-qb - disc.sqrt()) / (2.0 * qa), (-qb + disc.sqrt()) / (2.0 * qa)] }
            };
            let mut inside: Vec<f64> = turns.into_iter().filter(|u| *u > 0.0 && *u < 1.0).collect(); // unmetered: two turns at most
            inside.sort_by(f64::total_cmp);
            cuts.extend(inside);
            cuts.push(1.0);
            let mut passes = Vec::new();
            // unmetered: three pieces at most
            for piece in cuts.windows(2) {
                let (mut low, mut high) = (piece[0], piece[1]);
                let before = past(low);
                if before == past(high) {
                    continue;
                }
                for _ in 0..40 { // unmetered: forty halvings
                    let middle = (low + high) / 2.0;
                    if past(middle) == before {
                        low = middle;
                    } else {
                        high = middle;
                    }
                }
                passes.push(along(x1, x2, high) as f32);
            }
            passes
        }
    }
}

fn interpolation(curve: Curve) -> KeyFrameInterpolation {
    match curve {
        Curve::Linear => KeyFrameInterpolation::Linear,
        Curve::Hold => KeyFrameInterpolation::Hold,
        Curve::Cubic { x1, y1, x2, y2 } => KeyFrameInterpolation::Cubic { x1, y1, x2, y2 },
        Curve::SpringBounce(bounce) => KeyFrameInterpolation::Spring { strength: bounce },
    }
}

/// Engine initial value for an unset numeric property on a library engine tag.
fn tag_engine_default(engine: &str, property: &str) -> f64 {
    match (engine, property) {
        ("TextModifierGroup", "opacity" | "scaleX" | "scaleY") => 1.0,
        ("TextModifierRange", "modifyTo" | "falloffTo" | "strength") => 1.0,
        _ => 0.0,
    }
}

/// Engine initial value for an unset numeric property on `Model3dBase`
/// (matching `nux_engine::model3d::Model3dEntry`).
fn model3d_engine_default(symbol: &str) -> f64 {
    match symbol {
        "Model3dBase::distancePropertyKey" => 2.5,
        "Model3dBase::fovPropertyKey" => 35.0,
        "Model3dBase::exposurePropertyKey" => 1.0,
        _ => 0.0,
    }
}

/// Packs a WGSL `[r, g, b, a]` color default (`0.0..=1.0`) into `0xAARRGGBB`.
pub(super) fn pack_wgsl_color_default(rgba: [f32; 4]) -> u32 {
    let to_u8 = |v: f32| -> u32 { (v.clamp(0.0, 1.0) * 255.0).round() as u32 };
    (to_u8(rgba[3]) << 24) | (to_u8(rgba[0]) << 16) | (to_u8(rgba[1]) << 8) | to_u8(rgba[2])
}

/// `values`, the keys of a record of `kind`, each with the curve to the
/// next: a cubic segment of a number whose curve passes a bound of the
/// kind's range is cut there, and held at the bound while it is past it
/// ([`bound::held`]). Each key the cut adds is charged.
fn bounded(meter: &Meter, kind: ValueKind, values: Vec<(f32, V, Curve)>) -> Vec<(f32, V, KeyFrameInterpolation)> {
    let range = kind.range();
    let mut keys = Vec::new();
    for (at, (frame, value, curve)) in meter.each(values.iter().enumerate()) {
        let cut = match (value, curve, values.get(at + 1)) {
            (V::Double(start), Curve::Cubic { x1, y1, x2, y2 }, Some((to, V::Double(end), _))) => bound::held(*frame, *start, *to, *end, [*x1, *y1, *x2, *y2], range),
            _ => None,
        };
        match cut {
            Some(pieces) => {
                meter.charge(pieces.len());
                keys.extend(pieces.into_iter().map(|(frame, value, interpolation)| (frame, V::Double(value), interpolation))); // unmetered: charged above
            }
            None => keys.push((*frame, value.clone(), interpolation(*curve))),
        }
    }
    keys
}

/// A key at `frame` of `value`, as the typed model holds it: a number,
/// a color as its one `u32`, a uint word, or a boolean. `None` for a value
/// of any other type.
fn key_frame(id: String, frame: f32, value: &V, interpolation: KeyFrameInterpolation) -> Option<KeyFrame> {
    Some(match value {
        V::Double(number) => KeyFrame { id, frame, value_type: KeyedPropertyValueType::Number, value: (*number).into(), interpolation: Some(interpolation) },
        V::Color(color) => KeyFrame { id, frame, value_type: KeyedPropertyValueType::Color, value: (*color).into(), interpolation: Some(interpolation) },
        // A word of the engine's, `visibility`'s, held to the next key.
        V::Uint(value) => KeyFrame { id, frame, value_type: KeyedPropertyValueType::Uint, value: (*value).into(), interpolation: Some(KeyFrameInterpolation::Hold) },
        V::Bool(value) => KeyFrame { id, frame, value_type: KeyedPropertyValueType::Boolean, value: (*value).into(), interpolation: Some(KeyFrameInterpolation::Hold) },
        _ => return None,
    })
}

impl<'p> Emit<'p> {
    /// The refusals of the animations of `element`'s drawing, where the
    /// plan is written (UNIV-7827): a paint a key reaches that is left to
    /// `currentColor`, or keyed to it, where the `svg`'s `color` is worked
    /// out as the view runs, so no key holds the color it is drawn in
    /// (`svg.not_written_out`).
    pub(in crate::emit) fn part_refusals(&mut self, element: &'p ElementDecl, inherits: Inherits<'_>, cx: &Cx<'p>) {
        let Some(svg) = &element.svg else { return };
        if !matches!(inherits.own, look::Ink::Worked(_)) {
            return;
        }
        let program = self.program;
        let meter = self.m();
        let mut animated: Vec<(&'p ElementDecl, &'p [KeyedPaint])> = vec![(element, &svg.keyed)];
        let mut waiting: Vec<&'p ElementDecl> = meter.each(svg.parts.iter().rev()).collect();
        while let Some(part) = waiting.pop() {
            let Some(drawn) = &part.part else { continue };
            waiting.extend(meter.each(drawn.parts.iter().rev()));
            animated.push((part, &drawn.keyed));
        }
        // Each animation of each: its own, its enter/exit animations, and each it joins.
        let animated: Vec<(&'p ElementDecl, &'p Animation, &'p [KeyedPaint])> = meter
            .each(animated)
            .flat_map(|(one, paints)| one.keying().chain(one.enter_animation.iter()).map(move |animation| (one, animation, paints)))
            .collect();
        for (one, animation, paints) in meter.each(animated) {
            let Some(block) = program.keyframes.get(animation.keyframes) else { continue };
            // The paints this one keys: each paint of a part is keyed by
            // one of its animations.
            let keys = keyed(meter, animation.keyed(block));
            for paint in meter.each(paints).filter(|paint| keys.iter().any(|(name, _, _)| *name == paint.property)) { // unmetered: what a block keys, charged as it was gathered
                // A shape the walk drew in the current color, at rest or
                // under a value this animation keys: a part that writes
                // `color` gave it its own.
                let current = |drawn: &ShapePaint| matches!(drawn, ShapePaint::Paint(paint) if paint.current);
                let mut anim_value_indices: Vec<usize> = Vec::new();
                for frame in meter.each(animation.keyed(block)) {
                    for key in meter.each(&frame.keys) {
                        if key.property == paint.property
                            && let KeyValue::Part(val) = &key.value
                            && let Some(nth) = meter.each(&paint.values).position(|known| known == val)
                        {
                            meter.charge(anim_value_indices.len());
                            if !anim_value_indices.contains(&nth) { // unmetered: charged above
                                anim_value_indices.push(nth);
                            }
                        }
                    }
                }
                let follows_svg = meter.each(&paint.shapes).any(|target| {
                    current(&target.rest)
                        || meter.each(&anim_value_indices).any(|&nth| target.keyed.get(nth).is_some_and(current))
                });
                if !follows_svg {
                    continue;
                }
                let (name, tag, property) = (block.name.text.as_str(), one.tag.text.as_str(), paint.property.as_str());
                // One it joins is refused at its player's `animation=`, so
                // the part is named by its heading.
                let joined = !one.animation.as_ref().is_some_and(|own| core::ptr::eq(own, animation))
                    && !one.enter_animation.as_ref().is_some_and(|own| core::ptr::eq(own, animation))
                    && !one.exit_animation.as_ref().is_some_and(|own| core::ptr::eq(own, animation));
                let on = match (&one.id, joined) {
                    (Some(id), true) => format!("`{}{}{}`, a `{tag}`", words::QUOTE, id.text, words::QUOTE),
                    _ => format!("this `{tag}`"),
                };
                let message = format!("`{name}` keys `{property}` on {on}, whose `currentColor` follows its `svg`'s `color`, and that is worked out as the view runs");
                self.at = (cx.file, animation.span);
                let _ = self.refuse_here(ids::SVG_NOT_WRITTEN_OUT, message, ids::SVG_NOT_WRITTEN_OUT.remedy());
            }
        }
    }

    /// The refusals of `element`'s animation, where the plan is written:
    /// a text's look keyed on an element that shows no text
    /// (`style.text_only`), a property whose first or last frame its block
    /// leaves to the element's own value, worked out as the view runs
    /// (`keyframes.missing_frame`), and one keyed by an animation that
    /// plays once, which then puts back the element's own value, worked
    /// out (`animation.ends_bound`).
    pub(in crate::emit) fn motion_refusals(&mut self, element: &'p ElementDecl, above: Option<&'p ElementDecl>, placed_by_use: bool, inherits: Inherits<'_>, cx: &Cx<'p>) {
        for animation in self.m().each(element.keying()) {
            if let Some(gjoin) = self.m().each(&element.graphics_keys).find(|j| j.own && j.animation.clock == animation.clock) {
                self.motion_refused_frames(element, animation, &gjoin.box_frames, above, placed_by_use, inherits, cx);
            } else {
                self.motion_refused(element, animation, above, placed_by_use, inherits, cx);
            }
        }
        for gjoin in self.m().each(&element.graphics_keys) {
            if !gjoin.own {
                self.motion_refused_frames(element, &gjoin.animation, &gjoin.box_frames, above, placed_by_use, inherits, cx);
            }
            self.motion_refused_graphics(element, gjoin, inherits, cx);
        }
    }

    fn motion_refused_graphics(&mut self, element: &'p ElementDecl, join: &'p GraphicsKeyJoin, inherits: Inherits<'_>, cx: &Cx<'p>) {
        if join.frames.is_empty() {
            return;
        }
        let program = self.program;
        let Some(block) = program.keyframes.get(join.animation.keyframes) else { return };
        let meter = self.m();
        let (tag, name) = (element.tag.text.as_str(), block.name.text.as_str());
        let end = block.length().unwrap_or(100.0);
        let spelled = |at: f64| {
            let unit = if block.timed { "ms" } else { "%" };
            if at.fract() == 0.0 { format!("`{}{unit}`", at as i64) } else { format!("`{at}{unit}`") }
        };
        let heading = join.animation.heading.and_then(|at| block.headings.get(at)).map(|h| h.id.text.as_str());
        let mut keyed_attrs: Vec<(&'p str, &'p GraphicsKeyTarget, f64, f64)> = Vec::new();
        for frame in meter.each(&join.frames) {
            for key in meter.each(&frame.keys) {
                self.meter.charge(keyed_attrs.len().saturating_add(1));
                if let Some(entry) = keyed_attrs.iter_mut().find(|(_, existing_target, _, _)| *existing_target == &key.target) { // unmetered: charged above
                    entry.2 = entry.2.min(frame.at);
                    entry.3 = entry.3.max(frame.at);
                } else {
                    keyed_attrs.push((key.attribute.as_str(), &key.target, frame.at, frame.at));
                }
            }
        }
        for (keyed, target, first, last) in meter.each(keyed_attrs) {
            let is_bound = match target {
                GraphicsKeyTarget::Model3d(symbol) => element.model3d.as_ref().is_some_and(|model| {
                    let opt = match *symbol {
                        "Model3dBase::yawPropertyKey" => &model.yaw,
                        "Model3dBase::pitchPropertyKey" => &model.pitch,
                        "Model3dBase::distancePropertyKey" => &model.distance,
                        "Model3dBase::fovPropertyKey" => &model.fov,
                        "Model3dBase::exposurePropertyKey" => &model.exposure,
                        "Model3dBase::autoRotateSpeedPropertyKey" => &model.auto_rotate,
                        "Model3dBase::animationTimePropertyKey" => &model.clip_time,
                        _ => &None,
                    };
                    opt.as_ref().is_some_and(|shown| look::shown_fixed(meter, shown).is_none())
                }),
                GraphicsKeyTarget::ShaderDrawable(symbol) => element.shader.as_ref().is_some_and(|shader| {
                    let opt = match *symbol {
                        "ShaderDrawableBase::timeScalePropertyKey" => &shader.time_scale,
                        "ShaderDrawableBase::resolutionScalePropertyKey" => &shader.resolution_scale,
                        _ => &None,
                    };
                    opt.as_ref().is_some_and(|shown| look::shown_fixed(meter, shown).is_none())
                }),
                GraphicsKeyTarget::ShaderInput { name: input_name, .. } => element.shader.as_ref().is_some_and(|shader| {
                    meter
                        .each(&shader.inputs)
                        .find(|input| input.name.text == *input_name)
                        .is_some_and(|input| {
                            matches!(input.value, crate::checked::ShaderInputValue::Value(_))
                                && look::shader_input_fixed(meter, &program.tokens, input, inherits).is_none()
                        })
                }),
                GraphicsKeyTarget::Scene3d(symbol) => element.scene3d.as_deref().is_some_and(|scene3d| {
                    let opt = match *symbol {
                        "Scene3dBase::timeScalePropertyKey" => &scene3d.time_scale,
                        "Scene3dBase::exposurePropertyKey" => &scene3d.exposure,
                        "Scene3dBase::resolutionScalePropertyKey" => &scene3d.resolution_scale,
                        _ => &None,
                    };
                    opt.as_ref().is_some_and(|shown| look::shown_fixed(meter, shown).is_none())
                }),
                GraphicsKeyTarget::Scene3dInput { name: input_name, .. } => element.scene3d.as_deref().is_some_and(|scene3d| {
                    meter
                        .each(&scene3d.inputs)
                        .find(|input| input.name.text == *input_name)
                        .is_some_and(|input| {
                            matches!(input.value, crate::checked::Scene3dInputValue::Value(_))
                                && look::scene3d_input_fixed(meter, &program.tokens, input, inherits).is_none()
                        })
                }),
            };
            if !is_bound {
                continue;
            }
            self.at = (cx.file, join.animation.span);
            let missing: Vec<String> = [(first > 0.0, 0.0), (last < end, end)]
                .into_iter() // unmetered: fixed two endpoints
                .filter(|(missing, _)| *missing)
                .map(|(_, at)| spelled(at))
                .collect();
            if !missing.is_empty() {
                let (frames, which) = match missing.as_slice() {
                    [one] if first > 0.0 => (format!("a {one} frame"), "first frame"),
                    [one] => (format!("a {one} frame"), "last frame"),
                    [first_str, last_str, ..] => (format!("a {first_str} and a {last_str} frame"), "first and last frames"),
                    [] => continue,
                };
                let (message, fix) = match heading {
                    Some(id) => (
                        format!("`{name}` leaves `{keyed}` out of its {which} under `\"{id}\"`, which then hold that `{tag}`'s own `{keyed}`, and that is worked out as the view runs"),
                        format!("Add {frames} for `{keyed}` under `\"{id}\"` in `{name}`, with the value it starts or ends at."),
                    ),
                    None => (
                        format!("`{name}` leaves `{keyed}` out of its {which}, which then hold this `{tag}`'s own `{keyed}`, and that is worked out as the view runs"),
                        format!("Add {frames} for `{keyed}` to `{name}`, with the value it starts or ends at."),
                    ),
                };
                meter.charge(message.len().saturating_add(fix.len()));
                let _ = self.refuse_here(ids::KEYFRAMES_MISSING_FRAME, message, Remedy::written(Written::MissingFrame, fix));
            } else if join.animation.puts_back() {
                let message = format!("`{name}` plays once and then this `{tag}` goes back to its own `{keyed}`, which is worked out as the view runs");
                meter.charge(message.len());
                let _ = self.refuse_here(ids::ANIMATION_ENDS_BOUND, message, ids::ANIMATION_ENDS_BOUND.remedy());
            }
        }
    }

    /// [`Self::motion_refusals`] of one animation that keys `element`: its
    /// own, or one it joins as a heading of that animation's block names
    /// it, which is refused at the `animation=` of the element that plays
    /// it.
    fn motion_refused(&mut self, element: &'p ElementDecl, animation: &'p Animation, above: Option<&'p ElementDecl>, placed_by_use: bool, inherits: Inherits<'_>, cx: &Cx<'p>) {
        let Some(block) = self.program.keyframes.get(animation.keyframes) else { return };
        self.motion_refused_frames(element, animation, animation.keyed(block), above, placed_by_use, inherits, cx);
    }

    #[allow(clippy::too_many_arguments)]
    fn motion_refused_frames(
        &mut self,
        element: &'p ElementDecl,
        animation: &'p Animation,
        keyed_frames: &'p [FrameDecl],
        above: Option<&'p ElementDecl>,
        placed_by_use: bool,
        inherits: Inherits<'_>,
        cx: &Cx<'p>,
    ) {
        let program = self.program;
        let Some(block) = program.keyframes.get(animation.keyframes) else { return };
        let meter = self.m();
        let (tag, name) = (element.tag.text.as_str(), block.name.text.as_str());
        let end = block.length().unwrap_or(100.0);
        let spelled = |at: f64| {
            let unit = if block.timed { "ms" } else { "%" };
            if at.fract() == 0.0 { format!("`{}{unit}`", at as i64) } else { format!("`{at}{unit}`") }
        };
        // The heading its frames are under, when they are under one.
        let heading = animation.heading.and_then(|at| block.headings.get(at)).map(|heading| heading.id.text.as_str());
        for (keyed, first, last) in meter.each(keyed(meter, keyed_frames)) {
            // An `svg`'s paints are its drawing's, refused with its parts'
            // ([`Self::part_refusals`]).
            if words::PART_PAINT_KEYED.contains(&keyed) {
                continue;
            }
            let Some(property) = look::property(keyed) else { continue };
            self.at = (cx.file, animation.span);
            if property.text && !(element.shows_text() || element.paragraph()) {
                let message = format!("`{keyed}` is a text's look, and `{name}` keys it on this `{tag}`, which shows no text");
                let _ = self.refuse_here(ids::STYLE_TEXT_ONLY, message, ids::STYLE_TEXT_ONLY.remedy());
                continue;
            }
            if property.name == words::TEXT_DECORATION && element.input.is_some() {
                let message = format!("`{name}` keys `{keyed}` on this `input`, and a text field draws its text natively with no underline or line-through");
                let _ = self.refuse_here(ids::INPUT_DECORATION, message, ids::INPUT_DECORATION.remedy());
                continue;
            }
            if placed_by_use && !animation.exit && look::placed_by_use(keyed) {
                let message = format!("`{name}` keys `{keyed}` on this `{tag}`, the top element of a component that is used, and where that element sits is the use's");
                let _ = self.refuse_here(ids::ANIMATION_PLACEMENT, message, ids::ANIMATION_PLACEMENT.remedy());
                continue;
            }
            // Its resting value, by the decisions the scene writes the
            // records by. For a paragraph's text look (`font-size`,
            // `letter-spacing`), the checker moved the attribute onto each
            // run, so read it from the first run.
            let resting_on = if property.text && element.paragraph() {
                meter
                    .each(&element.children)
                    .find_map(|child| match child {
                        ViewNode::Element(run) => Some(run),
                        _ => None,
                    })
                    .unwrap_or(element)
            } else {
                element
            };
            let own = match look::resting(meter, &program.tokens, resting_on, above, property, inherits) {
                Resting::Written(value) => Some(value),
                Resting::Worked => None,
            };
            // A length eases from one key to the next only in one unit:
            // points or a percent, the element's own value among them
            // where a frame is left to it.
            if meter.each(property.aims).any(|aim| matches!(aim.kind, ValueKind::Percent(_))) {
                let leaves = first > 0.0 || last < end || animation.puts_back();
                // A value worked out when the file compiles is a number, and
                // counts as points: it is worked out after this check, so
                // even one worked out as 0, which is either unit written
                // out, counts as points (UNIV-7840).
                let mut units: Vec<bool> = Vec::new();
                let mut worked = false;
                for frame in meter.each(keyed_frames) {
                    for key in meter.each(&frame.keys).filter(|key| key.property == keyed) {
                        match &key.value {
                            KeyValue::Look(Keyed::Written(shown)) => units.extend(look::written_out(meter, &program.tokens, property, tag, shown, inherits).as_ref().and_then(unit)),
                            KeyValue::Look(Keyed::Worked(_)) => {
                                worked = true;
                                units.push(false);
                            }
                            // A part's value is keyed on its drawing.
                            KeyValue::Part(_) | KeyValue::Path(_) => {}
                        }
                    }
                }
                let held = own.as_ref().filter(|_| leaves).and_then(unit);
                let percent = |percent: bool| if percent { "as a percent" } else { "in points" };
                let counted = if worked { ", a value worked out when the file compiles counting as points" } else { "" };
                let message = if units.contains(&true) && units.contains(&false) {
                    Some(format!("`{name}` keys `{keyed}` both in points and as a percent{counted}: one key eases to the next only in one unit"))
                } else {
                    match (units.first(), held) {
                        (Some(&keys), Some(held)) if keys != held => Some(format!(
                            "`{name}` keys `{keyed}` {}{counted}, and this `{tag}`'s own `{keyed}`, which it shows where the block gives no key, is {}: one value eases to the next only in one unit",
                            percent(keys),
                            percent(held)
                        )),
                        _ => None,
                    }
                };
                if let Some(message) = message {
                    let _ = self.refuse_here(ids::KEYFRAMES_UNITS, message, ids::KEYFRAMES_UNITS.remedy());
                    continue;
                }
            }
            if own.is_some() {
                continue;
            }
            let missing: Vec<String> = [(first > 0.0, 0.0), (last < end, end)].into_iter().filter(|(missing, _)| *missing).map(|(_, at)| spelled(at)).collect();
            if !missing.is_empty() {
                let (frames, which) = match missing.as_slice() {
                    [one] if first > 0.0 => (format!("a {one} frame"), "first frame"),
                    [one] => (format!("a {one} frame"), "last frame"),
                    [first_str, last_str, ..] => (format!("a {first_str} and a {last_str} frame"), "first and last frames"),
                    [] => continue,
                };
                let (message, fix) = match heading {
                    Some(id) => (
                        format!("`{name}` leaves `{keyed}` out of its {which} under `\"{id}\"`, which then hold that `{tag}`'s own `{keyed}`, and that is worked out as the view runs"),
                        format!("Add {frames} for `{keyed}` under `\"{id}\"` in `{name}`, with the value it starts or ends at."),
                    ),
                    None => (
                        format!("`{name}` leaves `{keyed}` out of its {which}, which then hold this `{tag}`'s own `{keyed}`, and that is worked out as the view runs"),
                        format!("Add {frames} for `{keyed}` to `{name}`, with the value it starts or ends at."),
                    ),
                };
                meter.charge(message.len().saturating_add(fix.len()));
                let _ = self.refuse_here(ids::KEYFRAMES_MISSING_FRAME, message, Remedy::written(Written::MissingFrame, fix));
            } else if animation.puts_back() {
                let message = format!("`{name}` plays once and then this `{tag}` goes back to its own `{keyed}`, which is worked out as the view runs");
                let _ = self.refuse_here(ids::ANIMATION_ENDS_BOUND, message, ids::ANIMATION_ENDS_BOUND.remedy());
            }
        }
    }
}

impl<'p> Emit<'p> {
    /// `element`'s animation, drawn as `drawn`, gathered for the artboard's
    /// timelines and machine ([`Self::motions`]): each record it keys, and
    /// each key's value in it.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn animated(
        &mut self,
        board: &mut Board<'p>,
        keys: &Keys,
        viewed: &Viewed<'p>,
        element: &'p ElementDecl,
        drawn: Drawn,
        graphics: &GraphicsDrawn,
        runs: &[Texted],
        object: Option<ObjectId>,
        inherits: Inherits<'_>,
        worked: &[Target],
    ) -> Gen {
        if let Some(animation) = &element.animation {
            let ended = match (&element.animationend, object) {
                (None, _) => None,
                (Some(_), Some(object)) => Some((ended_event(object), None)),
                (Some(_), None) => return Err(self.fault("an element with `animationend=` and no object")),
            };
            let program = self.program;
            let Some(block) = program.keyframes.get(animation.keyframes) else {
                return Err(self.fault("an animation of no `keyframes` block"));
            };
            let cue = self.cued(element, animation, block, object)?;
            self.animated_one(board, keys, viewed, element, animation, drawn, graphics, runs, ended, cue, inherits, worked)?;
        }
        if let Some(animation) = &element.enter_animation {
            self.animated_one(board, keys, viewed, element, animation, drawn, graphics, runs, None, None, inherits, worked)?;
        }
        // Each animation it joins, on the clock of the element that plays
        // it ([`Self::motions`]): its end and its cue are that element's.
        for animation in self.m().each(&element.joins) {
            self.animated_one(board, keys, viewed, element, animation, drawn, graphics, runs, None, None, inherits, worked)?;
        }
        Ok(())
    }

    /// Joined-heading animations on `<shader>`, `<model3d>`, or `<scene3d>`
    /// elements placed in the scene file (`!join.own && !join.animation.exit`).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn graphics_joins_animated(
        &mut self,
        board: &mut Board<'p>,
        keys: &Keys,
        viewed: &Viewed<'p>,
        element: &'p ElementDecl,
        drawn: Drawn,
        graphics: &GraphicsDrawn,
        runs: &[Texted],
        inherits: Inherits<'_>,
        worked: &[Target],
    ) -> Gen {
        for join in self.m().each(&element.graphics_keys) {
            if join.own || join.animation.exit {
                continue;
            }
            let Some(block) = self.program.keyframes.get(join.animation.keyframes) else {
                return Err(self.fault("a graphics animation of no `keyframes` block"));
            };
            let frames = join.animation.frames(block);
            let duration = frames.duration;
            self.veil_keyed(board, viewed, element, &join.animation, drawn, inherits, false)?;
            let lookup = |_: &Meter, object: Aimed, key: u16| match object {
                Aimed::Record(local_id) => board.holds(local_id, key).cloned(),
                Aimed::StyleOf(at) => board.style_holds(at, key).cloned(),
                Aimed::Made { .. } => None,
            };
            let Some(mut tracks) = self.animation_tracks_from(
                keys,
                viewed,
                element,
                &join.animation,
                block,
                &join.box_frames,
                duration,
                drawn,
                runs,
                inherits,
                worked,
                &lookup,
            )? else {
                return Ok(());
            };
            let gfx_tracks = self.graphics_join_tracks(keys, viewed, element, join, graphics, inherits, &lookup)?;
            tracks.extend(gfx_tracks);
            if tracks.is_empty() {
                continue;
            }
            board.motions.push(Motion {
                clock: join.animation.clock,
                joined: true,
                authored_block: None,
                duration,
                delay: frames.delay,
                infinite: join.animation.infinite,
                alternate: join.animation.alternate,
                work: frames.work,
                fps: frames.fps,
                speed: frames.speed,
                quantize: block.quantize,
                tracks,
                haptics: Vec::new(),
                haptic_owner: None,
                ends: None,
                cue: None,
                state: join.animation.state,
                follow: None,
                made_arm: None,
                made_player: false,
            });
        }
        Ok(())
    }

    /// Joined-heading animations on command-made `<shader>`, `<model3d>`, or
    /// `<scene3d>` elements (`!join.own && !join.animation.exit`).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn graphics_joins_animated_made(
        &mut self,
        board: &mut Board<'p>,
        keys: &Keys,
        viewed: &Viewed<'p>,
        element: &'p ElementDecl,
        made: usize,
        base: u32,
        description: &element::Description<'p>,
        drawn: Drawn,
        graphics: &GraphicsDrawn,
        runs: &[Texted],
        inherits: Inherits<'_>,
        worked: &[Target],
    ) -> Gen {
        let position_of = |object: Aimed| -> Option<usize> {
            match object {
                Aimed::Record(local_id) => usize::try_from(local_id.checked_sub(base)?).ok(),
                Aimed::StyleOf(at) => {
                    let box_pos = usize::try_from(at.checked_sub(base)?).ok()?;
                    description.style_of(box_pos)
                }
                Aimed::Made { position, .. } => usize::try_from(position).ok(),
            }
        };
        for join in self.m().each(&element.graphics_keys) {
            if join.own || join.animation.exit {
                continue;
            }
            let Some(block) = self.program.keyframes.get(join.animation.keyframes) else {
                return Err(self.fault("a graphics animation of no `keyframes` block"));
            };
            let frames = join.animation.frames(block);
            let duration = frames.duration;
            self.veil_keyed(board, viewed, element, &join.animation, drawn, inherits, false)?;
            let lookup = |meter: &Meter, object: Aimed, key: u16| {
                let pos = position_of(object)?;
                description.holds(meter, pos, key).cloned()
            };
            let Some(mut raw_tracks) = self.animation_tracks_from(
                keys,
                viewed,
                element,
                &join.animation,
                block,
                &join.box_frames,
                duration,
                drawn,
                runs,
                inherits,
                worked,
                &lookup,
            )? else {
                return Ok(());
            };
            let gfx_tracks = self.graphics_join_tracks(keys, viewed, element, join, graphics, inherits, &lookup)?;
            raw_tracks.extend(gfx_tracks);
            if raw_tracks.is_empty() {
                continue;
            }
            let mut tracks = Vec::with_capacity(raw_tracks.len());
            for mut track in self.m().each(raw_tracks) {
                let Some(pos) = position_of(track.object).and_then(|pos| u32::try_from(pos).ok()) else {
                    return Err(self.fault("a graphics animation keying an object outside its made element"));
                };
                track.object = Aimed::Made { made, position: pos };
                tracks.push(track);
            }
            board.motions.push(Motion {
                clock: join.animation.clock,
                joined: true,
                authored_block: None,
                duration,
                delay: frames.delay,
                infinite: join.animation.infinite,
                alternate: join.animation.alternate,
                work: frames.work,
                fps: frames.fps,
                speed: frames.speed,
                quantize: block.quantize,
                tracks,
                haptics: Vec::new(),
                haptic_owner: None,
                ends: None,
                cue: None,
                state: join.animation.state,
                follow: None,
                made_arm: None,
                made_player: false,
            });
        }
        Ok(())
    }

    /// Exit-animation joins on command-made `<shader>`, `<model3d>`, or `<scene3d>` elements.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn graphics_joins_exit_made(
        &mut self,
        board: &mut Board<'p>,
        keys: &Keys,
        viewed: &Viewed<'p>,
        element: &'p ElementDecl,
        drawn: Drawn,
        graphics: &GraphicsDrawn,
        description: &element::Description<'p>,
        base: u32,
        inherits: Inherits<'_>,
        worked: &[Target],
        exit_joined: &mut Vec<(usize, Vec<MadeExitTrack>)>,
    ) -> Gen {
        for join in self.m().each(&element.graphics_keys) {
            if join.own || !join.animation.exit {
                continue;
            }
            self.veil_keyed(board, viewed, element, &join.animation, drawn, inherits, true)?;
            let tracks = self.made_exit_tracks_for(
                keys,
                viewed,
                element,
                &join.animation,
                Some(join),
                drawn,
                graphics,
                description,
                base,
                None,
                None,
                inherits,
                worked,
            )?;
            if !tracks.is_empty() {
                exit_joined.push((join.animation.clock, tracks));
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn graphics_join_tracks(
        &mut self,
        keys: &Keys,
        viewed: &Viewed<'p>,
        element: &'p ElementDecl,
        join: &'p GraphicsKeyJoin,
        graphics: &GraphicsDrawn,
        inherits: Inherits<'_>,
        lookup: &impl Fn(&Meter, Aimed, u16) -> Option<V>,
    ) -> Result<Vec<Track<'p>>, Stop> {
        if join.frames.is_empty() {
            return Ok(Vec::new());
        }
        let Some(block) = self.program.keyframes.get(join.animation.keyframes) else {
            return Err(self.fault("a graphics animation of no `keyframes` block"));
        };
        let meter = self.m();
        let frames = join.animation.frames(block);
        let duration = frames.duration;
        let end = block.length().unwrap_or(100.0);
        // Distinct keyed targets in authored order with their earliest/latest `at`.
        let mut keyed_attrs: Vec<(&'p str, &'p GraphicsKeyTarget, f64, f64)> = Vec::new();
        for frame in meter.each(&join.frames) {
            for key in meter.each(&frame.keys) {
                self.meter.charge(keyed_attrs.len().saturating_add(1));
                if let Some(entry) = keyed_attrs.iter_mut().find(|(_, existing_target, _, _)| *existing_target == &key.target) { // unmetered: charged above
                    entry.2 = entry.2.min(frame.at);
                    entry.3 = entry.3.max(frame.at);
                } else {
                    keyed_attrs.push((key.attribute.as_str(), &key.target, frame.at, frame.at));
                }
            }
        }
        let mut tracks = Vec::with_capacity(keyed_attrs.len());
        for (attr_name, target, first, last) in self.m().each(keyed_attrs) {
            match target {
                // `model3d ""` has no record to key until a file is chosen.
                GraphicsKeyTarget::Model3d(_)
                    if matches!(&element.model3d, Some(model) if matches!(model.source, crate::checked::Model3dSource::Empty)) => {}
                GraphicsKeyTarget::Model3d(symbol) => {
                    let Some(local_id) = graphics.model3d else {
                        return Err(self.fault("a `model3d` animation with no `Model3dBase` record"));
                    };
                    let property_key = keys.get(symbol);
                    let resting_default = model3d_engine_default(symbol);
                    self.push_graphics_number_track(
                        element,
                        join,
                        block,
                        duration,
                        end,
                        attr_name,
                        first,
                        last,
                        Aimed::Record(local_id),
                        property_key,
                        resting_default,
                        None,
                        lookup,
                        &mut tracks,
                    )?;
                }
                GraphicsKeyTarget::ShaderDrawable(symbol) => {
                    let Some(local_id) = graphics.shader else {
                        return Err(self.fault("a `shader` animation with no `ShaderDrawableBase` record"));
                    };
                    let property_key = keys.get(symbol);
                    self.push_graphics_number_track(
                        element,
                        join,
                        block,
                        duration,
                        end,
                        attr_name,
                        first,
                        last,
                        Aimed::Record(local_id),
                        property_key,
                        1.0,
                        None,
                        lookup,
                        &mut tracks,
                    )?;
                }
                GraphicsKeyTarget::Scene3d(symbol) => {
                    let Some(local_id) = graphics.scene3d else {
                        return Err(self.fault("a `scene3d` animation with no `Scene3dBase` record"));
                    };
                    let property_key = keys.get(symbol);
                    self.push_graphics_number_track(
                        element,
                        join,
                        block,
                        duration,
                        end,
                        attr_name,
                        first,
                        last,
                        Aimed::Record(local_id),
                        property_key,
                        1.0,
                        None,
                        lookup,
                        &mut tracks,
                    )?;
                }
                GraphicsKeyTarget::ShaderInput { name, kind, default } => {
                    let Some(&(input_node, _)) = graphics.shader_inputs.get(name.as_str()) else {
                        return Err(self.fault("a `shader` input animation with no `ShaderInput*` record"));
                    };
                    match kind {
                        ShaderInputKind::Float => {
                            let property_key = keys.get("ShaderInputFloatBase::valuePropertyKey");
                            let resting_default = default.map_or(0.0, |d| f64::from(d[0]));
                            self.push_graphics_number_track(
                                element,
                                join,
                                block,
                                duration,
                                end,
                                attr_name,
                                first,
                                last,
                                Aimed::Record(input_node),
                                property_key,
                                resting_default,
                                None,
                                lookup,
                                &mut tracks,
                            )?;
                        }
                        ShaderInputKind::Int | ShaderInputKind::Uint => {
                            let property_key = keys.get("ShaderInputIntBase::valuePropertyKey");
                            let resting_default = default.map_or(0.0, |d| f64::from(d[0]));
                            self.push_graphics_number_track(
                                element,
                                join,
                                block,
                                duration,
                                end,
                                attr_name,
                                first,
                                last,
                                Aimed::Record(input_node),
                                property_key,
                                resting_default,
                                None,
                                lookup,
                                &mut tracks,
                            )?;
                        }
                        ShaderInputKind::Color => {
                            let property_key = keys.get("ShaderInputColorBase::colorValuePropertyKey");
                            let resting_default = V::Color(default.map_or(0, pack_wgsl_color_default));
                            self.push_graphics_color_track(
                                viewed,
                                element,
                                join,
                                block,
                                duration,
                                end,
                                attr_name,
                                first,
                                last,
                                Aimed::Record(input_node),
                                property_key,
                                resting_default,
                                inherits,
                                lookup,
                                &mut tracks,
                            )?;
                        }
                        ShaderInputKind::Vec2 | ShaderInputKind::Vec3 | ShaderInputKind::Vec4 => {
                            let symbols: &[&str] = match kind {
                                ShaderInputKind::Vec2 => &[
                                    "ShaderInputVec2Base::xPropertyKey",
                                    "ShaderInputVec2Base::yPropertyKey",
                                ],
                                ShaderInputKind::Vec3 => &[
                                    "ShaderInputVec3Base::xPropertyKey",
                                    "ShaderInputVec3Base::yPropertyKey",
                                    "ShaderInputVec3Base::zPropertyKey",
                                ],
                                _ => &[
                                    "ShaderInputVec4Base::xPropertyKey",
                                    "ShaderInputVec4Base::yPropertyKey",
                                    "ShaderInputVec4Base::zPropertyKey",
                                    "ShaderInputVec4Base::wPropertyKey",
                                ],
                            };
                            for (comp_idx, &symbol) in symbols.iter().enumerate() { // unmetered: at most 4 components
                                let property_key = keys.get(symbol);
                                let resting_default = default.and_then(|d| d.get(comp_idx).copied()).map_or(0.0, f64::from);
                                self.push_graphics_number_track(
                                    element,
                                    join,
                                    block,
                                    duration,
                                    end,
                                    attr_name,
                                    first,
                                    last,
                                    Aimed::Record(input_node),
                                    property_key,
                                    resting_default,
                                    Some(comp_idx),
                                    lookup,
                                    &mut tracks,
                                )?;
                            }
                        }
                        ShaderInputKind::Bool | ShaderInputKind::Image | ShaderInputKind::Video => {}
                    }
                }
                GraphicsKeyTarget::Scene3dInput { name, kind } => {
                    let Some(&(input_node, _)) = graphics.scene3d_inputs.get(name.as_str()) else {
                        return Err(self.fault("a `scene3d` input animation with no `ScriptInput*` record"));
                    };
                    match kind {
                        Scene3dInputKind::Number => {
                            let property_key = keys.get("CustomPropertyNumberBase::propertyValuePropertyKey");
                            self.push_graphics_number_track(
                                element,
                                join,
                                block,
                                duration,
                                end,
                                attr_name,
                                first,
                                last,
                                Aimed::Record(input_node),
                                property_key,
                                0.0,
                                None,
                                lookup,
                                &mut tracks,
                            )?;
                        }
                        Scene3dInputKind::Color => {
                            let property_key = keys.get("CustomPropertyColorBase::propertyValuePropertyKey");
                            self.push_graphics_color_track(
                                viewed,
                                element,
                                join,
                                block,
                                duration,
                                end,
                                attr_name,
                                first,
                                last,
                                Aimed::Record(input_node),
                                property_key,
                                V::Color(0),
                                inherits,
                                lookup,
                                &mut tracks,
                            )?;
                        }
                        _ => {}
                    }
                }
            }
        }
        Ok(tracks)
    }

    #[allow(clippy::too_many_arguments)]
    fn push_graphics_number_track(
        &mut self,
        element: &'p ElementDecl,
        join: &'p GraphicsKeyJoin,
        block: &'p KeyframesDecl,
        duration: f32,
        end: f64,
        attr_name: &'p str,
        first: f64,
        last: f64,
        aimed: Aimed,
        property_key: u16,
        resting_default: f64,
        vec_component: Option<usize>,
        lookup: &impl Fn(&Meter, Aimed, u16) -> Option<V>,
        tracks: &mut Vec<Track<'p>>,
    ) -> Gen {
        let meter = self.m();
        let resting = match lookup(meter, aimed, property_key) {
            Some(V::Double(v)) => f64::from(v),
            _ => resting_default,
        };
        let mut written: Vec<(f32, f64, Curve)> = Vec::new();
        for frame in meter.each(&join.frames) {
            for key in meter.each(&frame.keys) {
                if key.attribute != attr_name {
                    continue;
                }
                let val = match (&key.value, vec_component) {
                    (GraphicsKeyValue::Number(n), None) => *n,
                    (GraphicsKeyValue::Vec(vals), Some(idx)) => vals.get(idx).map_or(resting_default, |&v| f64::from(v)),
                    _ => continue,
                };
                written.push((join.animation.key(block, frame.at), val, frame.curve.unwrap_or(join.animation.curve)));
            }
        }
        if written.is_empty() {
            return Ok(());
        }
        if first > 0.0 {
            written.insert(0, (0.0, resting, join.animation.curve));
        }
        if last < end {
            written.push((duration, resting, Curve::Linear));
        }
        let mut deduped: Vec<(f32, V, Curve)> = Vec::with_capacity(written.len());
        for (at, value, curve) in meter.each(written) {
            let stored_val = V::Double(stored(value));
            if let Some(prev) = deduped.last_mut()
                && (prev.0 - at).abs() <= f32::EPSILON
            {
                *prev = (at, stored_val, curve);
            } else {
                deduped.push((at, stored_val, curve));
            }
        }
        let keys = meter.each(deduped).map(|(at, val, curve)| (at, val, interpolation(curve))).collect();
        let own = (join.animation.puts_back() || join.animation.exit).then_some(V::Double(stored(resting)));
        tracks.push(Track { element, object: aimed, key: property_key, keys, own });
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn push_graphics_color_track(
        &mut self,
        viewed: &Viewed<'p>,
        element: &'p ElementDecl,
        join: &'p GraphicsKeyJoin,
        block: &'p KeyframesDecl,
        duration: f32,
        end: f64,
        attr_name: &'p str,
        first: f64,
        last: f64,
        aimed: Aimed,
        property_key: u16,
        resting_default: V,
        inherits: Inherits<'_>,
        lookup: &impl Fn(&Meter, Aimed, u16) -> Option<V>,
        tracks: &mut Vec<Track<'p>>,
    ) -> Gen {
        let program = self.program;
        let meter = self.m();
        let Some(color_prop) = look::property(words::COLOR_PROPERTY) else {
            return Err(self.fault("the look does not hold `color`"));
        };
        let resting = lookup(meter, aimed, property_key).unwrap_or(resting_default);
        let mut written: Vec<(f32, Option<V>, Curve)> = Vec::new();
        for frame in meter.each(&join.frames) {
            for key in meter.each(&frame.keys) {
                if key.attribute != attr_name {
                    continue;
                }
                let GraphicsKeyValue::Color(keyed) = &key.value else { continue };
                let value = match keyed {
                    Keyed::Written(shown) => look::written_out(meter, &program.tokens, color_prop, element.tag.text.as_str(), shown, inherits),
                    Keyed::Worked(expr) => self.frame_values.get(&(join.animation.keyframes, expr.span)).cloned(),
                };
                let Some(value) = value else {
                    if self.stopped() {
                        return Ok(());
                    }
                    return Err(self.fault("a graphics color frame value that is not worked out"));
                };
                let held_v = self.held(viewed, join.animation.span, attr_name, ValueKind::Color, &value)?;
                written.push((join.animation.key(block, frame.at), Some(held_v), frame.curve.unwrap_or(join.animation.curve)));
            }
        }
        if written.is_empty() {
            return Ok(());
        }
        if first > 0.0 {
            written.insert(0, (0.0, None, join.animation.curve));
        }
        if last < end {
            written.push((duration, None, Curve::Linear));
        }
        let mut deduped: Vec<(f32, V, Curve)> = Vec::with_capacity(written.len());
        for (at, value, curve) in meter.each(written) {
            let held_v = value.unwrap_or_else(|| resting.clone());
            if let Some(prev) = deduped.last_mut()
                && (prev.0 - at).abs() <= f32::EPSILON
            {
                *prev = (at, held_v, curve);
            } else {
                deduped.push((at, held_v, curve));
            }
        }
        let own = (join.animation.puts_back() || join.animation.exit).then_some(resting);
        tracks.push(Track {
            element,
            object: aimed,
            key: property_key,
            keys: bounded(meter, ValueKind::Color, deduped),
            own,
        });
        Ok(())
    }

    /// Joins on engine tags (`text-motion`, `text-range`, …) attached to a
    /// scene-file element, each keyed directly on the tag's engine record.
    pub(super) fn tags_animated(
        &mut self,
        board: &mut Board<'p>,
        element: &'p ElementDecl,
        tagged: &[(u32, &'p TagDecl)],
    ) -> Gen {
        for &(local_id, tag) in self.m().each(tagged) {
            for join in self.m().each(&tag.joins) {
                if join.animation.exit {
                    continue;
                }
                self.tag_join_motion(board, element, tag, join, Aimed::Record(local_id))?;
            }
        }
        Ok(())
    }

    /// Joins on engine tags attached to a command-made element.
    pub(super) fn tags_animated_made(
        &mut self,
        board: &mut Board<'p>,
        element: &'p ElementDecl,
        tagged: &[(u32, &'p TagDecl)],
        made: usize,
        base: u32,
    ) -> Gen {
        for &(local_id, tag) in self.m().each(tagged) {
            let Some(position) = local_id.checked_sub(base) else {
                return Err(self.fault("an engine tag animation keying an object outside its made element"));
            };
            for join in self.m().each(&tag.joins) {
                if join.animation.exit {
                    continue;
                }
                self.tag_join_motion(board, element, tag, join, Aimed::Made { made, position })?;
            }
        }
        Ok(())
    }

    /// Exit-animation joins on engine tags attached to a command-made element.
    pub(super) fn tags_exit_made(
        &mut self,
        element: &'p ElementDecl,
        tagged: &[(u32, &'p TagDecl)],
        base: u32,
        exit_joined: &mut Vec<(usize, Vec<MadeExitTrack>)>,
    ) -> Gen {
        for &(local_id, tag) in self.m().each(tagged) {
            let Some(position) = local_id.checked_sub(base) else {
                return Err(self.fault("an engine tag exit animation keying an object outside its made element"));
            };
            for join in self.m().each(&tag.joins) {
                if !join.animation.exit {
                    continue;
                }
                let tracks = self.tag_join_tracks(element, tag, join, Aimed::Made { made: 0, position })?;
                if tracks.is_empty() {
                    continue;
                }
                let exit_tracks: Vec<MadeExitTrack> = self
                    .m()
                    .each(tracks)
                    .map(|track| MadeExitTrack {
                        position,
                        key: track.key,
                        keys: track.keys,
                        resting: track.own,
                    })
                    .collect();
                exit_joined.push((join.animation.clock, exit_tracks));
            }
        }
        Ok(())
    }

    fn tag_join_motion(
        &mut self,
        board: &mut Board<'p>,
        element: &'p ElementDecl,
        tag: &'p TagDecl,
        join: &'p TagJoin,
        aimed: Aimed,
    ) -> Gen {
        let Some(block) = self.program.keyframes.get(join.animation.keyframes) else {
            return Err(self.fault("an engine tag animation of no `keyframes` block"));
        };
        let frames = join.animation.frames(block);
        let tracks = self.tag_join_tracks(element, tag, join, aimed)?;
        if tracks.is_empty() {
            return Ok(());
        }
        board.motions.push(Motion {
            clock: join.animation.clock,
            joined: true,
            authored_block: None,
            duration: frames.duration,
            delay: frames.delay,
            infinite: join.animation.infinite,
            alternate: join.animation.alternate,
            work: frames.work,
            fps: frames.fps,
            speed: frames.speed,
            quantize: block.quantize,
            tracks,
            haptics: Vec::new(),
            haptic_owner: None,
            ends: None,
            cue: None,
            state: join.animation.state,
            follow: None,
            made_arm: None,
            made_player: false,
        });
        Ok(())
    }

    fn tag_join_tracks(
        &mut self,
        element: &'p ElementDecl,
        tag: &'p TagDecl,
        join: &'p TagJoin,
        aimed: Aimed,
    ) -> Result<Vec<Track<'p>>, Stop> {
        let Some(block) = self.program.keyframes.get(join.animation.keyframes) else {
            return Err(self.fault("an engine tag animation of no `keyframes` block"));
        };
        let frames = join.animation.frames(block);
        let duration = frames.duration;
        let end = block.length().unwrap_or(100.0);
        // Collect distinct engine property names keyed by this join, with their earliest/latest `at`.
        let mut keyed_props: Vec<(&'p str, f64, f64)> = Vec::new();
        for frame in self.m().each(&join.frames) {
            for key in self.m().each(&frame.keys) {
                self.meter.charge(keyed_props.len().saturating_add(1));
                if let Some(entry) = keyed_props.iter_mut().find(|(prop, _, _)| *prop == key.property.as_str()) { // unmetered: charged above
                    entry.1 = entry.1.min(frame.at);
                    entry.2 = entry.2.max(frame.at);
                } else {
                    keyed_props.push((key.property.as_str(), frame.at, frame.at));
                }
            }
        }
        let engine = tag.engine.as_str();
        let mut tracks = Vec::with_capacity(keyed_props.len());
        for (prop_name, first, last) in self.m().each(keyed_props) {
            let symbol = format!("{engine}Base::{prop_name}PropertyKey");
            self.meter.charge(symbol.len());
            let Some(property_key) = Keys::engine(&symbol) else {
                return Err(self.fault(&format!("the engine has no `{symbol}`")));
            };
            let resting = self
                .m()
                .each(&tag.settings)
                .filter_map(|(name, value)| {
                    if name == prop_name
                        && let TagValue::Number(number) = value
                    {
                        Some(*number)
                    } else {
                        None
                    }
                })
                .last()
                .unwrap_or_else(|| tag_engine_default(engine, prop_name));
            let mut written: Vec<(f32, f64, Curve)> = Vec::new();
            for frame in self.m().each(&join.frames) {
                for key in self.m().each(&frame.keys) {
                    if key.property == prop_name {
                        written.push((join.animation.key(block, frame.at), key.value, frame.curve.unwrap_or(join.animation.curve)));
                    }
                }
            }
            if first > 0.0 {
                written.insert(0, (0.0, resting, join.animation.curve));
            }
            if last < end {
                written.push((duration, resting, Curve::Linear));
            }
            // Collapse duplicate frame times (keeping last), matching `landed`.
            let mut deduped: Vec<(f32, V, Curve)> = Vec::with_capacity(written.len());
            for (at, value, curve) in self.m().each(written) {
                let stored_val = V::Double(stored(value));
                if let Some(prev) = deduped.last_mut()
                    && (prev.0 - at).abs() <= f32::EPSILON
                {
                    *prev = (at, stored_val, curve);
                } else {
                    deduped.push((at, stored_val, curve));
                }
            }
            let keys = if (engine, prop_name) == ("TextModifierGroup", "opacity") {
                bounded(self.m(), ValueKind::Fraction, deduped)
            } else {
                self.m().each(deduped).map(|(at, val, curve)| (at, val, interpolation(curve))).collect()
            };
            let own = (join.animation.puts_back() || join.animation.exit).then_some(V::Double(stored(resting)));
            tracks.push(Track { element, object: aimed, key: property_key, keys, own });
        }
        Ok(tracks)
    }

    /// One animation that keys `element`, gathered as [`Self::animated`]
    /// says, with the event it fires when it ends and its cue, if any.
    #[allow(clippy::too_many_arguments)]
    fn animated_one(
        &mut self,
        board: &mut Board<'p>,
        keys: &Keys,
        viewed: &Viewed<'p>,
        element: &'p ElementDecl,
        animation: &'p Animation,
        drawn: Drawn,
        graphics: &GraphicsDrawn,
        runs: &[Texted],
        ended: Option<(String, Option<u32>)>,
        cue: Option<Cued>,
        inherits: Inherits<'_>,
        worked: &[Target],
    ) -> Gen {
        let program = self.program;
        let Some(block) = program.keyframes.get(animation.keyframes) else {
            return Err(self.fault("an animation of no `keyframes` block"));
        };
        // Its duration, delay, work area and keys, in the frames the
        // checks judged ([`crate::checked::Animation::frames`]).
        let frames = animation.frames(block);
        let duration = frames.duration;
        self.veil_keyed(board, viewed, element, animation, drawn, inherits, false)?;
        let gjoin = element.graphics_keys.iter().find(|j| j.own && j.animation.clock == animation.clock); // unmetered: few graphics joins per element
        let keyed_frames = gjoin.map_or_else(|| animation.keyed(block), |j| j.box_frames.as_slice());
        let lookup = |_: &Meter, object: Aimed, key: u16| match object {
            Aimed::Record(local_id) => board.holds(local_id, key).cloned(),
            Aimed::StyleOf(at) => board.style_holds(at, key).cloned(),
            Aimed::Made { .. } => None,
        };
        let Some(mut tracks) = self.animation_tracks_from(keys, viewed, element, animation, block, keyed_frames, duration, drawn, runs, inherits, worked, &lookup)? else {
            return Ok(());
        };
        if let Some(gjoin) = gjoin {
            let gfx_tracks = self.graphics_join_tracks(keys, viewed, element, gjoin, graphics, inherits, &lookup)?;
            tracks.extend(gfx_tracks);
        }
        // One it joins, not its own: its tracks play on the clock of the
        // element that plays it.
        let is_own = element.animation.as_ref().is_some_and(|own| core::ptr::eq(own, animation))
            || element.enter_animation.as_ref().is_some_and(|own| core::ptr::eq(own, animation));
        let joined = !is_own;
        let follow = (!joined).then(|| animation.follow.as_ref()).flatten().map(|follow| FollowLink {
            source: follow.source,
            axis: follow.axis,
            unit: follow.unit,
            range_start: follow.range_start,
            range_end: follow.range_end,
            record: None,
        });
        let haptics = if !joined { haptic_beats(self.m(), animation, block) } else { Vec::new() };
        let haptic_owner = (!haptics.is_empty()).then_some(Aimed::Record(drawn.at));
        board.motions.push(Motion {
            clock: animation.clock,
            joined,
            authored_block: (!joined).then(|| block.name.text.clone()),
            duration,
            delay: frames.delay,
            infinite: animation.infinite,
            alternate: animation.alternate,
            work: frames.work,
            fps: frames.fps,
            speed: frames.speed,
            quantize: block.quantize,
            tracks,
            haptics,
            haptic_owner,
            ends: ended,
            cue,
            state: animation.state,
            follow,
            made_arm: None,
            made_player: false,
        });
        Ok(())
    }

    /// `element`'s animations (own time-based or followed `animation=`, plus
    /// every joined heading in `element.joins`, including `animator` states) on
    /// an element made by command, gathered from its closed
    /// [`element::Description`] for [`Self::motions`].
    #[allow(clippy::too_many_arguments)]
    pub(super) fn animated_made(
        &mut self,
        board: &mut Board<'p>,
        keys: &Keys,
        viewed: &Viewed<'p>,
        element: &'p ElementDecl,
        made: usize,
        arm: Option<ArmId>,
        base: u32,
        description: &element::Description<'p>,
        drawn: Drawn,
        graphics: &GraphicsDrawn,
        runs: &[Texted],
        object: Option<ObjectId>,
        inherits: Inherits<'_>,
        worked: &[Target],
    ) -> Gen {
        if let Some(animation) = &element.animation {
            let ended = match (&element.animationend, object) {
                (None, _) => None,
                (Some(_), Some(object)) => Some((ended_event(object), None)),
                (Some(_), None) => return Err(self.fault("an element with `animationend=` and no object")),
            };
            let program = self.program;
            let Some(block) = program.keyframes.get(animation.keyframes) else {
                return Err(self.fault("an animation of no `keyframes` block"));
            };
            let cue = self.cued(element, animation, block, object)?;
            self.animated_made_one(board, keys, viewed, element, animation, made, arm, base, description, drawn, graphics, runs, ended, cue, inherits, worked)?;
        }
        if let Some(animation) = &element.enter_animation {
            self.animated_made_one(board, keys, viewed, element, animation, made, arm, base, description, drawn, graphics, runs, None, None, inherits, worked)?;
        }
        for animation in self.m().each(&element.joins) {
            self.animated_made_one(board, keys, viewed, element, animation, made, arm, base, description, drawn, graphics, runs, None, None, inherits, worked)?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn animated_made_one(
        &mut self,
        board: &mut Board<'p>,
        keys: &Keys,
        viewed: &Viewed<'p>,
        element: &'p ElementDecl,
        animation: &'p Animation,
        made: usize,
        arm: Option<ArmId>,
        base: u32,
        description: &element::Description<'p>,
        drawn: Drawn,
        graphics: &GraphicsDrawn,
        runs: &[Texted],
        ended: Option<(String, Option<u32>)>,
        cue: Option<Cued>,
        inherits: Inherits<'_>,
        worked: &[Target],
    ) -> Gen {
        let program = self.program;
        let Some(block) = program.keyframes.get(animation.keyframes) else {
            return Err(self.fault("an animation of no `keyframes` block"));
        };
        let frames = animation.frames(block);
        let duration = frames.duration;
        self.veil_keyed(board, viewed, element, animation, drawn, inherits, false)?;
        let position_of = |object: Aimed| -> Option<usize> {
            match object {
                Aimed::Record(local_id) => usize::try_from(local_id.checked_sub(base)?).ok(),
                Aimed::StyleOf(at) => {
                    let box_pos = usize::try_from(at.checked_sub(base)?).ok()?;
                    description.style_of(box_pos)
                }
                Aimed::Made { position, .. } => usize::try_from(position).ok(),
            }
        };
        let gjoin = element.graphics_keys.iter().find(|j| j.own && j.animation.clock == animation.clock); // unmetered: few graphics joins per element
        let keyed_frames = gjoin.map_or_else(|| animation.keyed(block), |j| j.box_frames.as_slice());
        let lookup = |meter: &Meter, object: Aimed, key: u16| {
            let pos = position_of(object)?;
            description.holds(meter, pos, key).cloned()
        };
        let Some(mut raw_tracks) = self.animation_tracks_from(keys, viewed, element, animation, block, keyed_frames, duration, drawn, runs, inherits, worked, &lookup)? else {
            return Ok(());
        };
        if let Some(gjoin) = gjoin {
            let gfx_tracks = self.graphics_join_tracks(keys, viewed, element, gjoin, graphics, inherits, &lookup)?;
            raw_tracks.extend(gfx_tracks);
        }
        let mut tracks = Vec::with_capacity(raw_tracks.len());
        for mut track in self.m().each(raw_tracks) {
            let Some(pos) = position_of(track.object).and_then(|pos| u32::try_from(pos).ok()) else {
                return Err(self.fault("an animation keying an object outside its made element"));
            };
            track.object = Aimed::Made { made, position: pos };
            tracks.push(track);
        }
        let is_own = element.animation.as_ref().is_some_and(|own| core::ptr::eq(own, animation))
            || element.enter_animation.as_ref().is_some_and(|own| core::ptr::eq(own, animation));
        let joined = !is_own;
        let follow = (!joined).then(|| animation.follow.as_ref()).flatten().map(|follow| FollowLink {
            source: follow.source,
            axis: follow.axis,
            unit: follow.unit,
            range_start: follow.range_start,
            range_end: follow.range_end,
            record: None,
        });
        let haptics = if !joined { haptic_beats(self.m(), animation, block) } else { Vec::new() };
        let haptic_owner = (!haptics.is_empty())
            .then(|| position_of(Aimed::Record(drawn.at)).and_then(|pos| u32::try_from(pos).ok()).map(|position| Aimed::Made { made, position }))
            .flatten();
        board.motions.push(Motion {
            clock: animation.clock,
            joined,
            authored_block: (!joined).then(|| block.name.text.clone()),
            duration,
            delay: frames.delay,
            infinite: animation.infinite,
            alternate: animation.alternate,
            work: frames.work,
            fps: frames.fps,
            speed: frames.speed,
            quantize: block.quantize,
            tracks,
            haptics,
            haptic_owner,
            ends: ended,
            cue,
            state: animation.state,
            follow,
            made_arm: (!joined).then_some(arm).flatten(),
            made_player: !joined,
        });
        Ok(())
    }

    /// Build the tracks of one animation on `element`, reading any missing
    /// resting value through `lookup`. Returns `Ok(None)` when compilation
    /// has already stopped on a refusal.
    #[allow(clippy::too_many_arguments)]
    fn animation_tracks_from(
        &mut self,
        keys: &Keys,
        viewed: &Viewed<'p>,
        element: &'p ElementDecl,
        animation: &'p Animation,
        block: &'p KeyframesDecl,
        keyed_frames: &'p [FrameDecl],
        duration: f32,
        drawn: Drawn,
        runs: &[Texted],
        inherits: Inherits<'_>,
        worked: &[Target],
        lookup: &impl Fn(&Meter, Aimed, u16) -> Option<V>,
    ) -> Result<Option<Vec<Track<'p>>>, Stop> {
        let program = self.program;
        let meter = self.m();
        let tag = element.tag.text.as_str();
        let end = block.length().unwrap_or(100.0);
        let mut tracks = Vec::new();
        for (name, first, last) in self.m().each(keyed(meter, keyed_frames)) {
            // An `svg`'s paints are its drawing's ([`Self::parts_animated`]).
            if words::PART_PAINT_KEYED.contains(&name) {
                continue;
            }
            // `visibility` reaches each layout record beneath the box too,
            // keyed once every record is written ([`Self::veiled`]).
            if name == words::VISIBILITY {
                continue;
            }
            let Some(property) = look::property(name) else {
                return Err(self.fault("a keyed property the look does not hold"));
            };
            // Its keys as written, at their frames; `None` for a frame
            // the block leaves to the element's resting value.
            let mut written: Vec<(f32, Option<Value>, Curve)> = Vec::new();
            for one in meter.each(keyed_frames) {
                for key in meter.each(&one.keys).filter(|key| key.property == name) {
                    let value = match &key.value {
                        KeyValue::Look(Keyed::Written(shown)) => look::written_out(meter, &program.tokens, property, tag, shown, inherits),
                        // What the machine worked it out as ([`Self::frame_values`]).
                        KeyValue::Look(Keyed::Worked(expr)) => self.frame_values.get(&(animation.keyframes, expr.span)).cloned(),
                        KeyValue::Part(_) | KeyValue::Path(_) => return Err(self.fault("a part's value keyed on a box")),
                    };
                    let Some(value) = value else {
                        if self.stopped() {
                            return Ok(None);
                        }
                        return Err(self.fault("a frame's value that is not worked out"));
                    };
                    written.push((animation.key(block, one.at), Some(value), one.curve.unwrap_or(animation.curve)));
                }
            }
            // The frames it leaves out hold the element's resting value,
            // which the animation puts back too when it plays once, unless
            // a state of an `animator` plays it and holds its last frame.
            let (starts, ends) = (first > 0.0, last < end);
            if starts {
                written.insert(0, (0.0, None, animation.curve));
            }
            if ends {
                written.push((duration, None, Curve::Linear));
            }
            let landed = landed(meter, written);
            let rests = landed.iter().any(|(_, value, _)| value.is_none()) || animation.puts_back(); // unmetered: charged as each was landed
            for aim in self.m().each(property.aims) {
                let key = keys.get(aim.key);
                let mut places: Vec<(Aimed, ValueKind)> = Vec::new();
                if aim.record == Record::Style {
                    places.push((Aimed::StyleOf(drawn.at), aim.kind));
                } else {
                    let locals = drawn.locals_for_property(aim.record, property.name);
                    let mut any = false;
                    for local_id in locals.into_iter().flatten() { // unmetered: at most four border sides
                        places.push((Aimed::Record(local_id), aim.kind));
                        any = true;
                    }
                    if !any && element.paragraph() {
                        for run in meter.each(runs) {
                            let local_id = match aim.record {
                                Record::TextStyle => Some(run.style),
                                Record::TextColor => Some(run.color),
                                Record::Optical => Some(run.optical),
                                Record::Weight => Some(run.weight),
                                Record::TextDecoration => run.decoration,
                                Record::TextCss => run.css_text,
                                _ => None,
                            };
                            if let Some(local_id) = local_id {
                                places.push((Aimed::Record(local_id), aim.kind));
                            }
                        }
                    }
                }
                if let Some(local_id) = drawn.hinted(aim.record) {
                    places.push((Aimed::Record(local_id), aim.kind));
                }
                for (object, kind) in meter.each(places) {
                    // Its resting value, read back from the record the
                    // scene wrote, or the engine's starting value of a
                    // record that starts at it ([`Record::starts_initial`]).
                    let resting = if rests {
                        let local_id = match object {
                            Aimed::Record(local_id) | Aimed::StyleOf(local_id) => local_id,
                            Aimed::Made { position, .. } => position,
                        };
                        let held = lookup(meter, object, key);
                        if meter.each(worked).any(|target| target.local_id == local_id && target.property == key) {
                            // Refused where the plan is written.
                            if self.stopped() {
                                return Ok(None);
                            }
                            return Err(self.fault("an element's resting value worked out under an animation that leaves it a frame"));
                        }
                        Some(match held {
                            Some(held) => held,
                            None => self.held(viewed, animation.span, name, kind, &property.start(tag))?,
                        })
                    } else {
                        None
                    };
                    let mut values = Vec::new();
                    let mut shadow_none = Vec::new();
                    let shadow_color = matches!(kind, ValueKind::Shadow(ShadowPart::Color) | ValueKind::Filter(FilterPart::DropShadowColor));
                    for (at, value, curve) in meter.each(&landed) {
                        let (held_value, is_none) = match (value, &resting) {
                            (Some(value), _) => {
                                let held_v = self.held(viewed, animation.span, name, kind, value)?;
                                let none = shadow_color && (matches!(value, Value::Text(text) if text.trim() == words::NONE) || matches!(held_v, V::Color(0)));
                                (held_v, none)
                            }
                            (None, Some(resting)) => (resting.clone(), shadow_color && matches!(resting, V::Color(0))),
                            (None, None) => return Err(self.fault("a frame left to a resting value not read")),
                        };
                        values.push((*at, held_value, *curve));
                        if shadow_color {
                            shadow_none.push(is_none);
                        }
                    }
                    // The engine interpolates RGBA channels directly, so give a
                    // `box-shadow: none` frame the RGB of its nearest colored
                    // shadow neighbor at alpha 0 so fading preserves its hue
                    // instead of darkening through black.
                    if shadow_color {
                        recolor_none_shadows(meter, &mut values, &shadow_none);
                    }
                    let own = resting.filter(|_| animation.puts_back());
                    tracks.push(Track { element, object, key, keys: bounded(meter, kind, values), own });
                }
            }
        }
        Ok(Some(tracks))
    }

    /// `element`'s cue, with `animationcue=`: its block's cue at the frame
    /// of one play it falls on ([`Animation::key`]), heard on `object`.
    fn cued(&mut self, element: &ElementDecl, animation: &Animation, block: &KeyframesDecl, object: Option<ObjectId>) -> Result<Option<Cued>, crate::emit::Stop> {
        Ok(match (&element.animationcue, object, &block.cue) {
            (None, _, _) => None,
            (Some(_), Some(object), Some(cue)) => Some(Cued { at: animation.key(block, cue.at), event: cued_event(object), fired: None }),
            (Some(_), None, _) => return Err(self.fault("an element with `animationcue=` and no object")),
            (Some(_), _, None) => return Err(self.fault("an element with `animationcue=` whose block has no cue")),
        })
    }

    /// The animations of `element`'s drawing (UNIV-7827): the paints its
    /// own animation keys on the shapes that take them, timed as it is,
    /// and each part's, on the part's node and the paints it passes down.
    /// `current` is the color a paint left to `currentColor` rests at,
    /// none where the `svg`'s `color` is worked out as the view runs, which
    /// a key of such a paint is refused for ([`Self::part_refusals`]).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn parts_animated(
        &mut self,
        board: &mut Board<'p>,
        keys: &Keys,
        viewed: &Viewed<'p>,
        element: &'p ElementDecl,
        svg: &'p Svg,
        records: &PartRecords,
        current: Option<u32>,
        inherits: Inherits<'_>,
    ) -> Gen {
        if let Some(animation) = &element.animation
            && !svg.keyed.is_empty()
        {
            // Join the `svg` element's own motion (already pushed by
            // `animated`) so paint tracks attach to its one player and a
            // box-only own animation does not emit a second empty player.
            let one = PartMotion { element, animation, part: None, ends: None, cue: None, paints: &svg.keyed, joined: true };
            self.part_animated(board, keys, viewed, one, records, current, inherits, None)?;
        }
        if let Some(animation) = &element.enter_animation
            && !svg.keyed.is_empty()
        {
            let one = PartMotion { element, animation, part: None, ends: None, cue: None, paints: &svg.keyed, joined: true };
            self.part_animated(board, keys, viewed, one, records, current, inherits, None)?;
        }
        for animation in self.m().each(&element.joins) {
            if !svg.keyed.is_empty() {
                let one = PartMotion { element, animation, part: None, ends: None, cue: None, paints: &svg.keyed, joined: true };
                self.part_animated(board, keys, viewed, one, records, current, inherits, None)?;
            }
        }
        let mut waiting: Vec<&'p ElementDecl> = self.m().each(svg.parts.iter().rev()).collect();
        while let Some(part) = waiting.pop() {
            let Some(drawn) = &part.part else { continue };
            waiting.extend(self.m().each(drawn.parts.iter().rev()));
            if let Some(moved) = &drawn.moved
                && let Some(keyed) = &moved.keyed_origin
            {
                let nodes = records.origins.get(&part.span).copied().unwrap_or_default();
                let part_node = records.nodes.get(&part.span).copied();
                self.origin_animated(board, keys, part, moved, keyed, nodes, part_node, None)?;
            }
            if part.animation.is_none() && part.joins.is_empty() {
                continue;
            }
            let Some(node) = records.nodes.get(&part.span).copied() else {
                return Err(self.fault("a part with an animation and no node"));
            };
            if let Some(animation) = &part.animation {
                let object = viewed.parts.get(&part.span).copied();
                if let Some(object) = object {
                    board.objects.push(ObjectAddress { object, local_id: node });
                }
                let ends = match (&part.animationend, object) {
                    (None, _) => None,
                    (Some(_), Some(object)) => Some((ended_event(object), None)),
                    (Some(_), None) => return Err(self.fault("a part with `animationend=` and no object")),
                };
                let program = self.program;
                let Some(block) = program.keyframes.get(animation.keyframes) else {
                    return Err(self.fault("an animation of no `keyframes` block"));
                };
                let cue = self.cued(part, animation, block, object)?;
                let one = PartMotion { element: part, animation, part: Some((drawn, node)), ends, cue, paints: &drawn.keyed, joined: false };
                self.part_animated(board, keys, viewed, one, records, current, inherits, None)?;
            }
            // Each animation it joins, on the clock of the `svg` or the
            // part that plays it ([`Self::motions`]): its end and its cue
            // are that one's.
            for animation in self.m().each(&part.joins) {
                let one = PartMotion { element: part, animation, part: Some((drawn, node)), ends: None, cue: None, paints: &drawn.keyed, joined: true };
                self.part_animated(board, keys, viewed, one, records, current, inherits, None)?;
            }
        }
        Ok(())
    }

    /// The animations of a command-made `svg`'s drawing: returns the
    /// `(node_position, object_id)` pairs of any parts with `animationend=` or
    /// `animationcue=` so [`Emit::made_rows`] attaches their plan `ObjectId`s.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn parts_animated_made(
        &mut self,
        board: &mut Board<'p>,
        keys: &Keys,
        viewed: &Viewed<'p>,
        element: &'p ElementDecl,
        svg: &'p Svg,
        records: &PartRecords,
        made: usize,
        arm: Option<ArmId>,
        base: u32,
        current: Option<u32>,
        inherits: Inherits<'_>,
    ) -> Result<Vec<(u32, ObjectId)>, Stop> {
        let mut part_objects = Vec::new();
        let made_ctx = Some((made, arm, base));
        if let Some(animation) = &element.animation
            && !svg.keyed.is_empty()
        {
            // Join the `svg` element's own motion (already pushed by
            // `animated_made`) so paint tracks share its one command motion
            // or follow motion.
            let one = PartMotion { element, animation, part: None, ends: None, cue: None, paints: &svg.keyed, joined: true };
            self.part_animated(board, keys, viewed, one, records, current, inherits, made_ctx)?;
        }
        if let Some(animation) = &element.enter_animation
            && !svg.keyed.is_empty()
        {
            let one = PartMotion { element, animation, part: None, ends: None, cue: None, paints: &svg.keyed, joined: true };
            self.part_animated(board, keys, viewed, one, records, current, inherits, made_ctx)?;
        }
        for animation in self.m().each(&element.joins) {
            if !svg.keyed.is_empty() {
                let one = PartMotion { element, animation, part: None, ends: None, cue: None, paints: &svg.keyed, joined: true };
                self.part_animated(board, keys, viewed, one, records, current, inherits, made_ctx)?;
            }
        }
        let mut waiting: Vec<&'p ElementDecl> = self.m().each(svg.parts.iter().rev()).collect();
        while let Some(part) = waiting.pop() {
            let Some(drawn) = &part.part else { continue };
            waiting.extend(self.m().each(drawn.parts.iter().rev()));
            if let Some(moved) = &drawn.moved
                && let Some(keyed) = &moved.keyed_origin
            {
                let nodes = records.origins.get(&part.span).copied().unwrap_or_default();
                let part_node = records.nodes.get(&part.span).copied();
                self.origin_animated(board, keys, part, moved, keyed, nodes, part_node, made_ctx)?;
            }
            if part.animation.is_none() && part.joins.is_empty() {
                continue;
            }
            let Some(node) = records.nodes.get(&part.span).copied() else {
                return Err(self.fault("a part with an animation and no node"));
            };
            if let Some(animation) = &part.animation {
                let object = viewed.parts.get(&part.span).copied();
                if let Some(object) = object {
                    let Some(pos) = node.checked_sub(base) else {
                        return Err(self.fault("a part node outside its made svg"));
                    };
                    part_objects.push((pos, object));
                }
                let ends = match (&part.animationend, object) {
                    (None, _) => None,
                    (Some(_), Some(object)) => Some((ended_event(object), None)),
                    (Some(_), None) => return Err(self.fault("a part with `animationend=` and no object")),
                };
                let program = self.program;
                let Some(block) = program.keyframes.get(animation.keyframes) else {
                    return Err(self.fault("an animation of no `keyframes` block"));
                };
                let cue = self.cued(part, animation, block, object)?;
                let one = PartMotion { element: part, animation, part: Some((drawn, node)), ends, cue, paints: &drawn.keyed, joined: false };
                self.part_animated(board, keys, viewed, one, records, current, inherits, made_ctx)?;
            }
            for animation in self.m().each(&part.joins) {
                let one = PartMotion { element: part, animation, part: Some((drawn, node)), ends: None, cue: None, paints: &drawn.keyed, joined: true };
                self.part_animated(board, keys, viewed, one, records, current, inherits, made_ctx)?;
            }
        }
        Ok(part_objects)
    }

    /// Keys the origin wrapper nodes of `element`, a moved part whose
    /// `fill-box` reference box changes with a keyed `d` (UNIV-8001), on
    /// each non-exit `d` clock.
    #[allow(clippy::too_many_arguments)]
    fn origin_animated(
        &mut self,
        board: &mut Board<'p>,
        keys: &Keys,
        element: &'p ElementDecl,
        moved: &'p SvgMoved,
        keyed: &'p KeyedOrigin,
        nodes: OriginNodes,
        part_node: Option<u32>,
        made: Option<(usize, Option<ArmId>, u32)>,
    ) -> Gen {
        let meter = self.m();
        let (x_key, y_key) = (keys.get("NodeBase::xPropertyKey"), keys.get("NodeBase::yPropertyKey"));
        let origin_separated = moved.separate_origin || keyed.keys_origin;
        let translate_base = if origin_separated { (0.0, 0.0) } else { moved.at };
        for clock_entry in meter.each(&keyed.clocks) {
            if clock_entry.exit {
                continue;
            }
            let puts_back = !clock_entry.infinite && clock_entry.state.is_none();
            let mut tracks = Vec::new();
            let mut push_xy = |local_id: u32, rest: (f64, f64), pick: &dyn Fn(&OriginKey) -> (f64, f64)| -> Result<(), ()> {
                let aimed = match made {
                    None => Aimed::Record(local_id),
                    Some((made_idx, _, base)) => Aimed::Made { made: made_idx, position: local_id.checked_sub(base).ok_or(())? },
                };
                let mut xs = Vec::new();
                let mut ys = Vec::new();
                for frame in meter.each(&clock_entry.frames) {
                    let (x, y) = pick(frame);
                    let interp = interpolation(frame.curve);
                    xs.push((frame.at, V::Double(stored(x)), interp.clone()));
                    ys.push((frame.at, V::Double(stored(y)), interp));
                }
                tracks.push(Track {
                    element,
                    object: aimed,
                    key: x_key,
                    keys: xs,
                    own: puts_back.then(|| V::Double(stored(rest.0))),
                });
                tracks.push(Track {
                    element,
                    object: aimed,
                    key: y_key,
                    keys: ys,
                    own: puts_back.then(|| V::Double(stored(rest.1))),
                });
                Ok(())
            };
            if let Some(above) = nodes.above {
                let rest = moved.above.first().map_or((0.0, 0.0), |node| (node.x, node.y));
                if push_xy(above, rest, &|frame| frame.above).is_err() {
                    return Err(self.fault("a keyed origin node outside its made svg"));
                }
            }
            if let Some(origin) = nodes.origin
                && push_xy(origin, keyed.rest_origin, &|frame| frame.origin).is_err()
            {
                return Err(self.fault("a keyed origin node outside its made svg"));
            }
            if let Some(inverse) = nodes.inverse
                && push_xy(inverse, (0.0, 0.0), &|frame| frame.inverse).is_err()
            {
                return Err(self.fault("a keyed origin node outside its made svg"));
            }
            if keyed.keys_translate_rest
                && !clock_entry.keys_own_translate
                && let Some(node) = part_node
            {
                let rest = (translate_base.0 + moved.translate.0, translate_base.1 + moved.translate.1);
                if push_xy(node, rest, &|frame| (translate_base.0 + frame.translate.0, translate_base.1 + frame.translate.1)).is_err() {
                    return Err(self.fault("a keyed origin translate node outside its made svg"));
                }
            }
            if tracks.is_empty() {
                continue;
            }
            board.motions.push(Motion {
                clock: clock_entry.clock,
                joined: true,
                authored_block: None,
                duration: 0.0,
                delay: 0.0,
                infinite: clock_entry.infinite,
                alternate: false,
                work: None,
                fps: 1000.0,
                speed: 1.0,
                quantize: false,
                tracks,
                haptics: Vec::new(),
                haptic_owner: None,
                ends: None,
                cue: None,
                state: clock_entry.state,
                follow: None,
                made_arm: None,
                made_player: false,
            });
        }
        Ok(())
    }

    /// Exit-animation joins on inner parts of a command-made `svg` (including
    /// any exit `KeyedOrigin` tracks for morphed `d` inside `fill-box` groups).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn parts_exit_made(
        &mut self,
        keys: &Keys,
        viewed: &Viewed<'p>,
        svg: &'p Svg,
        records: &PartRecords,
        made: usize,
        base: u32,
        current: Option<u32>,
        inherits: Inherits<'_>,
        exit_joined: &mut Vec<(usize, Vec<MadeExitTrack>)>,
    ) -> Gen {
        let (x_key, y_key) = (keys.get("NodeBase::xPropertyKey"), keys.get("NodeBase::yPropertyKey"));
        let mut waiting: Vec<&'p ElementDecl> = self.m().each(svg.parts.iter().rev()).collect();
        while let Some(part) = waiting.pop() {
            let Some(drawn) = &part.part else { continue };
            waiting.extend(self.m().each(drawn.parts.iter().rev()));
            if let Some(moved) = &drawn.moved
                && let Some(keyed) = &moved.keyed_origin
            {
                let nodes = records.origins.get(&part.span).copied().unwrap_or_default();
                let part_node = records.nodes.get(&part.span).copied();
                let origin_separated = moved.separate_origin || keyed.keys_origin;
                let translate_base = if origin_separated { (0.0, 0.0) } else { moved.at };
                for clock_entry in self.m().each(&keyed.clocks) {
                    if !clock_entry.exit {
                        continue;
                    }
                    let mut tracks = Vec::new();
                    let mut push_xy = |local_id: u32, rest: (f64, f64), pick: &dyn Fn(&OriginKey) -> (f64, f64)| -> Result<(), ()> {
                        let position = local_id.checked_sub(base).ok_or(())?;
                        let mut xs = Vec::new();
                        let mut ys = Vec::new();
                        for frame in self.m().each(&clock_entry.frames) {
                            let (x, y) = pick(frame);
                            let interp = interpolation(frame.curve);
                            xs.push((frame.at, V::Double(stored(x)), interp.clone()));
                            ys.push((frame.at, V::Double(stored(y)), interp));
                        }
                        tracks.push(MadeExitTrack { position, key: x_key, keys: xs, resting: Some(V::Double(stored(rest.0))) });
                        tracks.push(MadeExitTrack { position, key: y_key, keys: ys, resting: Some(V::Double(stored(rest.1))) });
                        Ok(())
                    };
                    if let Some(above) = nodes.above {
                        let rest = moved.above.first().map_or((0.0, 0.0), |node| (node.x, node.y));
                        if push_xy(above, rest, &|frame| frame.above).is_err() {
                            return Err(self.fault("a keyed exit origin node outside its made svg"));
                        }
                    }
                    if let Some(origin) = nodes.origin
                        && push_xy(origin, keyed.rest_origin, &|frame| frame.origin).is_err()
                    {
                        return Err(self.fault("a keyed exit origin node outside its made svg"));
                    }
                    if let Some(inverse) = nodes.inverse
                        && push_xy(inverse, (0.0, 0.0), &|frame| frame.inverse).is_err()
                    {
                        return Err(self.fault("a keyed exit origin node outside its made svg"));
                    }
                    if keyed.keys_translate_rest
                        && !clock_entry.keys_own_translate
                        && let Some(node) = part_node
                    {
                        let rest = (translate_base.0 + moved.translate.0, translate_base.1 + moved.translate.1);
                        if push_xy(node, rest, &|frame| (translate_base.0 + frame.translate.0, translate_base.1 + frame.translate.1)).is_err() {
                            return Err(self.fault("a keyed exit origin translate node outside its made svg"));
                        }
                    }
                    if !tracks.is_empty() {
                        exit_joined.push((clock_entry.clock, tracks));
                    }
                }
            }
            if part.exit_joins.is_empty() {
                continue;
            }
            let Some(node) = records.nodes.get(&part.span).copied() else {
                return Err(self.fault("a part with an exit animation and no node"));
            };
            for animation in self.m().each(&part.exit_joins) {
                let Some(block) = self.program.keyframes.get(animation.keyframes) else {
                    return Err(self.fault("an exit animation of no `keyframes` block"));
                };
                let tracks = self.part_tracks(keys, viewed, part, animation, block, Some((drawn, node)), &drawn.keyed, records, current, inherits, Some((made, None, base)))?;
                let mut exit_tracks = Vec::with_capacity(tracks.len());
                for track in self.m().each(tracks) {
                    let Aimed::Made { position, .. } = track.object else {
                        return Err(self.fault("a part exit track targeting outside its made svg"));
                    };
                    exit_tracks.push(MadeExitTrack { position, key: track.key, keys: track.keys, resting: track.own });
                }
                if !exit_tracks.is_empty() {
                    exit_joined.push((animation.clock, exit_tracks));
                }
            }
        }
        Ok(())
    }

    /// One animation of a drawing, its tracks gathered as [`Self::animated`]
    /// gathers a box's: a frame a block leaves out holds the value the
    /// property rests at, which the checker worked out.
    #[allow(clippy::too_many_arguments)]
    fn part_animated(
        &mut self,
        board: &mut Board<'p>,
        keys: &Keys,
        viewed: &Viewed<'p>,
        one: PartMotion<'p>,
        records: &PartRecords,
        current: Option<u32>,
        inherits: Inherits<'_>,
        made: Option<(usize, Option<ArmId>, u32)>,
    ) -> Gen {
        let PartMotion { element, animation, part, ends, cue, paints, joined } = one;
        let program = self.program;
        let Some(block) = program.keyframes.get(animation.keyframes) else {
            return Err(self.fault("an animation of no `keyframes` block"));
        };
        let frames = animation.frames(block);
        let duration = frames.duration;
        let tracks = self.part_tracks(keys, viewed, element, animation, block, part, paints, records, current, inherits, made)?;
        let haptics = if !joined && part.is_some() { haptic_beats(self.m(), animation, block) } else { Vec::new() };
        if part.is_none() && joined && tracks.is_empty() && ends.is_none() && cue.is_none() && haptics.is_empty() {
            return Ok(());
        }
        let follow = (!joined).then_some(animation.follow.as_ref()).flatten().map(|follow| FollowLink {
            source: follow.source,
            axis: follow.axis,
            unit: follow.unit,
            range_start: follow.range_start,
            range_end: follow.range_end,
            record: None,
        });
        let (made_arm, made_player) = match made {
            Some((_, arm, _)) => ((!joined).then_some(arm).flatten(), !joined),
            None => (None, false),
        };
        let haptic_owner = if !haptics.is_empty() {
            part.and_then(|(_, node)| match made {
                Some((made_idx, _, base)) => node.checked_sub(base).map(|position| Aimed::Made { made: made_idx, position }),
                None => Some(Aimed::Record(node)),
            })
        } else {
            None
        };
        board.motions.push(Motion {
            clock: animation.clock,
            joined,
            authored_block: (!joined && part.is_some()).then(|| block.name.text.clone()),
            duration,
            delay: frames.delay,
            infinite: animation.infinite,
            alternate: animation.alternate,
            work: frames.work,
            fps: frames.fps,
            speed: frames.speed,
            quantize: block.quantize,
            tracks,
            haptics,
            haptic_owner,
            ends,
            cue,
            state: animation.state,
            follow,
            made_arm,
            made_player,
        });
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn part_tracks(
        &mut self,
        keys: &Keys,
        viewed: &Viewed<'p>,
        element: &'p ElementDecl,
        animation: &'p Animation,
        block: &'p KeyframesDecl,
        part: Option<(&'p SvgPart, u32)>,
        paints: &'p [KeyedPaint],
        records: &PartRecords,
        current: Option<u32>,
        inherits: Inherits<'_>,
        made: Option<(usize, Option<ArmId>, u32)>,
    ) -> Result<Vec<Track<'p>>, Stop> {
        let program = self.program;
        let meter = self.m();
        let tag = element.tag.text.as_str();
        let end = block.length().unwrap_or(100.0);
        let frames = animation.frames(block);
        let duration = frames.duration;
        let mut tracks = Vec::new();
        for (name, first, last) in self.m().each(keyed(meter, animation.keyed(block))) {
            // The `svg`'s own animation keys its box's look too, written
            // with its box's ([`Self::animated`]).
            if part.is_none() && !words::PART_PAINT_KEYED.contains(&name) {
                continue;
            }
            // Its keys as written, at their frames; `None` for a frame
            // the block leaves to the resting value.
            let mut written: Vec<(f32, Option<&'p KeyValue>, Curve)> = Vec::new();
            for one in meter.each(animation.keyed(block)) {
                for key in meter.each(&one.keys).filter(|key| key.property == name) {
                    written.push((animation.key(block, one.at), Some(&key.value), one.curve.unwrap_or(animation.curve)));
                }
            }
            if first > 0.0 {
                written.insert(0, (0.0, None, animation.curve));
            }
            if last < end {
                written.push((duration, None, Curve::Linear));
            }
            let landed = landed(meter, written);
            // Each record it keys, the key, and each key's value there and
            // whether it is a paint's `none`, from the value written, or
            // the resting value with none; and the range an eased number
            // is held in, where it has one ([`bounded`]).
            let mut places: Vec<(u32, u16, Vec<(f32, V, Curve, bool)>, V, Option<ValueKind>)> = Vec::new();
            match (name, part) {
                ("opacity", Some((drawn, node))) => {
                    let Some(property) = look::property(name) else {
                        return Err(self.fault("a part's `opacity` the look does not hold"));
                    };
                    let Some(aim) = property.aims.first() else {
                        return Err(self.fault("a part's `opacity` with no aim"));
                    };
                    let resting = V::Double(stored(drawn.opacity));
                    let mut values = Vec::new();
                    for (at, value, curve) in meter.each(&landed) {
                        let value = match value {
                            Some(KeyValue::Look(keyed)) => {
                                let value = match keyed {
                                    Keyed::Written(shown) => look::written_out(meter, &program.tokens, property, tag, shown, inherits),
                                    // What the machine worked it out as ([`Self::frame_values`]).
                                    Keyed::Worked(expr) => self.frame_values.get(&(animation.keyframes, expr.span)).cloned(),
                                };
                                let Some(value) = value else {
                                    if self.stopped() {
                                        return Ok(Vec::new());
                                    }
                                    return Err(self.fault("a part's frame value that is not worked out"));
                                };
                                self.held(viewed, animation.span, name, aim.kind, &value)?
                            }
                            Some(KeyValue::Part(_) | KeyValue::Path(_)) => return Err(self.fault("a part's `opacity` read as SVG's")),
                            None => resting.clone(),
                        };
                        values.push((*at, value, *curve, false));
                    }
                    places.push((node, keys.get(aim.key), values, resting, Some(aim.kind)));
                }
                ("rotate" | "scale" | "translate", Some((drawn, node))) => {
                    let Some(moved) = &drawn.moved else {
                        return Err(self.fault("a part its animation moves with no move of its own"));
                    };
                    // A frame's move is read as a box's is, by the look, and
                    // stored by its one rule ([`crate::check::stored_move`]):
                    // each of the look's aims takes its number of it, which
                    // the part's node holds as a box's holds it, a
                    // `translate` from where the node sits ([`SvgMoved::at`]).
                    let Some(property) = look::property(name) else {
                        return Err(self.fault("a part's move the look does not hold"));
                    };
                    let origin_separated = moved.separate_origin || moved.keyed_origin.as_ref().is_some_and(|keyed| keyed.keys_origin);
                    let from = if name == "translate" && !origin_separated { [moved.at.0, moved.at.1] } else { [0.0, 0.0] };
                    let rests = match name {
                        "rotate" => vec![moved.rotate.to_radians()],
                        "scale" => vec![moved.scale.0, moved.scale.1],
                        _ => vec![from[0] + moved.translate.0, from[1] + moved.translate.1],
                    };
                    let same_clock_origin = moved.keyed_origin.as_ref().and_then(|keyed| {
                        meter
                            .each(&keyed.clocks)
                            .find(|c| c.clock == animation.clock && c.state == animation.state && c.exit == animation.exit)
                    });
                    for (nth, aim) in meter.each(property.aims.iter().enumerate()) {
                        let (Some(rest), Some(from)) = (rests.get(nth).copied(), from.get(nth).copied()) else {
                            return Err(self.fault("a part's move with an aim it does not rest at"));
                        };
                        let mut values = Vec::new();
                        for (at, value, curve) in meter.each(&landed) {
                            let number = match value {
                                Some(KeyValue::Look(keyed)) => {
                                    let value = match keyed {
                                        Keyed::Written(shown) => look::written_out(meter, &program.tokens, property, tag, shown, inherits),
                                        // What the machine worked it out as ([`Self::frame_values`]).
                                        Keyed::Worked(expr) => self.frame_values.get(&(animation.keyframes, expr.span)).cloned(),
                                    };
                                    let Some(value) = value else {
                                        if self.stopped() {
                                            return Ok(Vec::new());
                                        }
                                        return Err(self.fault("a part's move that is not worked out"));
                                    };
                                    let V::Double(number) = self.held(viewed, animation.span, name, aim.kind, &value)? else {
                                        return Err(self.fault("a part's move held as no number"));
                                    };
                                    from + f64::from(number)
                                }
                                Some(KeyValue::Part(_) | KeyValue::Path(_)) => return Err(self.fault("a part's move read as SVG's")),
                                None => match same_clock_origin.filter(|_| name == "translate") {
                                    Some(keyed) => {
                                        let translate = meter.each(&keyed.frames).filter(|frame| frame.at <= *at).last().map_or(moved.translate, |frame| frame.translate);
                                        from + if nth == 0 { translate.0 } else { translate.1 }
                                    }
                                    None => rest,
                                },
                            };
                            values.push((*at, V::Double(stored(number)), *curve, false));
                        }
                        // A turn, a scale and a move ease past any value,
                        // as CSS's do.
                        places.push((node, keys.get(aim.key), values, V::Double(stored(rest)), None));
                    }
                }
                ("stroke-dasharray" | "stroke-dashoffset", _) => {
                    // Each frame's dashes as the walk read them, written
                    // as the engine's dash and gap: `dash - offset` and the
                    // gap, which the checker held to the dashes it draws as
                    // SVG does (`keyframes.dash_not_keyable`). Both are
                    // affine in the keyed value, so a key between two
                    // frames eases as SVG's does.
                    let Some(paint) = meter.each(paints).find(|paint| paint.property == name) else {
                        return Err(self.fault("a keyed dash that reaches no shape"));
                    };
                    let engine = |paint: ShapePaint| match paint {
                        ShapePaint::Dash(ShapeDash { pattern: DashPattern::Pair(on, off), offset, .. }) => Some([on - offset, off]),
                        _ => None,
                    };
                    for target in meter.each(&paint.shapes) {
                        let Some(ids) = records.shapes.get(&target.part).and_then(|shapes| shapes.get(target.shape)) else {
                            return Err(self.fault("a keyed dash's shape with no records"));
                        };
                        let Some((dash, gap)) = ids.dashes else {
                            if self.stopped() {
                                return Ok(Vec::new());
                            }
                            return Err(self.fault("a keyed dash's stroke with no dash object"));
                        };
                        let Some(resting) = engine(target.rest) else {
                            return Err(self.fault("a keyed dash that rests at no dash and gap"));
                        };
                        let (mut dashes, mut gaps) = (Vec::new(), Vec::new());
                        for (at, value, curve) in meter.each(&landed) {
                            let drawn = match value {
                                Some(KeyValue::Part(value)) => meter.each(&paint.values).position(|one| one == value).and_then(|nth| target.keyed.get(nth)).copied().and_then(engine),
                                Some(KeyValue::Look(_) | KeyValue::Path(_)) => return Err(self.fault("a part's dash read as the look's")),
                                None => Some(resting),
                            };
                            let Some([on, off]) = drawn else {
                                return Err(self.fault("a keyed dash of no dash and gap"));
                            };
                            dashes.push((*at, V::Double(stored(on)), *curve, false));
                            gaps.push((*at, V::Double(stored(off)), *curve, false));
                        }
                        let length = keys.get("DashBase::lengthPropertyKey");
                        places.push((dash, length, dashes, V::Double(stored(resting[0])), Some(ValueKind::Size)));
                        // The offset keyed leaves the gap as it rests.
                        if name == "stroke-dasharray" {
                            places.push((gap, length, gaps, V::Double(stored(resting[1])), Some(ValueKind::Size)));
                        }
                    }
                }
                ("trim-start" | "trim-end" | "trim-offset", _) => {
                    let Some(paint) = meter.each(paints).find(|paint| paint.property == name) else {
                        return Err(self.fault("a keyed trim that reaches no shape"));
                    };
                    let prop_key = keys.get(match name {
                        "trim-start" => "TrimPathBase::startPropertyKey",
                        "trim-end" => "TrimPathBase::endPropertyKey",
                        _ => "TrimPathBase::offsetPropertyKey",
                    });
                    for target in meter.each(&paint.shapes) {
                        let Some(ids) = records.shapes.get(&target.part).and_then(|shapes| shapes.get(target.shape)) else {
                            return Err(self.fault("a keyed trim's shape with no records"));
                        };
                        let Some(trim_id) = ids.trim else {
                            continue;
                        };
                        let ShapePaint::Trim(resting) = target.rest else {
                            return Err(self.fault("a keyed trim that rests at no trim value"));
                        };
                        let mut values = Vec::new();
                        for (at, value, curve) in meter.each(&landed) {
                            let val = match value {
                                Some(KeyValue::Part(crate::checked::PartValue::Trim(v))) => *v,
                                Some(KeyValue::Part(_)) => return Err(self.fault("a keyed trim with non-trim value")),
                                Some(KeyValue::Look(_) | KeyValue::Path(_)) => return Err(self.fault("a part's trim read as the look's")),
                                None => resting,
                            };
                            values.push((*at, V::Double(stored(val)), *curve, false));
                        }
                        let range = (name != "trim-offset").then_some(ValueKind::Fraction);
                        places.push((trim_id, prop_key, values, V::Double(stored(resting)), range));
                    }
                }
                ("fill" | "stroke" | "stroke-width", _) => {
                    let Some(paint) = meter.each(paints).find(|paint| paint.property == name) else {
                        return Err(self.fault("a keyed paint that reaches no shape"));
                    };
                    for target in meter.each(&paint.shapes) {
                        let Some(ids) = records.shapes.get(&target.part).and_then(|shapes| shapes.get(target.shape)) else {
                            return Err(self.fault("a keyed paint's shape with no records"));
                        };
                        let (local_id, key) = match (name, ids.fill, ids.stroke) {
                            ("fill", Some(color), _) => (color, "SolidColorBase::colorValuePropertyKey"),
                            ("stroke", _, Some((_, color))) => (color, "SolidColorBase::colorValuePropertyKey"),
                            ("stroke-width", _, Some((stroke, _))) => (stroke, "StrokeBase::thicknessPropertyKey"),
                            // A shape that draws none of it.
                            _ => continue,
                        };
                        // The paint as the walk drew it on the shape: a
                        // color, its current color in the `svg`'s, or a
                        // width; none is clear, and flips.
                        let drawn = |paint: ShapePaint| -> Option<(V, bool)> {
                            Some(match paint {
                                ShapePaint::None => (V::Color(0), true),
                                ShapePaint::Paint(paint) if paint.current => {
                                    let color = current?;
                                    (V::Color(faded(color, alpha(color) * alpha(paint.color))), false)
                                }
                                ShapePaint::Paint(paint) => (V::Color(paint.color), false),
                                ShapePaint::Width(width) => (V::Double(stored(width)), false),
                                // Keyed by its own arm above.
                                ShapePaint::Dash(_) | ShapePaint::Trim(_) => return None,
                            })
                        };
                        let Some((resting, rests_none)) = drawn(target.rest) else {
                            // Refused where the plan is written.
                            if self.stopped() {
                                return Ok(Vec::new());
                            }
                            return Err(self.fault("a keyed paint that rests at no color"));
                        };
                        let mut values = Vec::new();
                        for (at, value, curve) in meter.each(&landed) {
                            let (value, none) = match value {
                                Some(KeyValue::Part(value)) => {
                                    // The walk of this value, by its place
                                    // among the paint's values.
                                    let walked = meter.each(&paint.values).position(|one| one == value).and_then(|nth| target.keyed.get(nth));
                                    match walked.copied().and_then(drawn) {
                                        Some(drawn) => drawn,
                                        None if self.stopped() => return Ok(Vec::new()),
                                        None => return Err(self.fault("a keyed paint of no color")),
                                    }
                                }
                                Some(KeyValue::Look(_) | KeyValue::Path(_)) => return Err(self.fault("a part's paint read as the look's")),
                                None => (resting.clone(), rests_none),
                            };
                            values.push((*at, value, *curve, none));
                        }
                        // A width is held at 0, as CSS holds a
                        // `stroke-width` an eased key would take below.
                        let range = (name == "stroke-width").then_some(ValueKind::Size);
                        places.push((local_id, keys.get(key), values, resting, range));
                    }
                }
                // A `path`'s `d` (UNIV-7802): each vertex keyed point by
                // point, its place and, where it has handles under any `d`,
                // each handle's angle and length, in each record of it.
                (words::PATH_DATA, Some((drawn, _))) => {
                    // A `path` that draws nothing, at rest or keyed, keys
                    // nothing.
                    let Some(shape) = drawn.shapes.first() else { continue };
                    let Some(shaped) = &drawn.shaped else {
                        return Err(self.fault("a keyed `d` with no shapes walked"));
                    };
                    let Some(ids) = records.shapes.get(&element.span).and_then(|shapes| shapes.first()) else {
                        return Err(self.fault("a keyed `d` with no records"));
                    };
                    let flat = |contours: &[SymbolContour]| -> Vec<SymbolVertex> { meter.each(contours).flat_map(|contour| contour.vertices.iter().copied()).collect() };
                    let rest = flat(&shape.contours);
                    let walked: Vec<Vec<SymbolVertex>> = meter.each(&shaped.contours).map(|contours| flat(contours)).collect();
                    let mut frames: Vec<(f32, &[SymbolVertex], Curve)> = Vec::new();
                    for (at, value, curve) in meter.each(&landed) {
                        let vertices = match value {
                            Some(KeyValue::Path(text)) => match meter.each(&shaped.values).position(|one| one == text).and_then(|nth| walked.get(nth)) {
                                Some(vertices) => vertices.as_slice(),
                                None => return Err(self.fault("a keyed `d` not walked")),
                            },
                            None => rest.as_slice(),
                            Some(_) => return Err(self.fault("a part's `d` read as another value")),
                        };
                        if vertices.len() != rest.len() {
                            return Err(self.fault("a keyed `d` of other points"));
                        }
                        frames.push((*at, vertices, *curve));
                    }
                    let handled = |vertex: &SymbolVertex| vertex.in_distance.abs() > f64::EPSILON || vertex.out_distance.abs() > f64::EPSILON;
                    for (nth, resting) in meter.each(rest.iter().enumerate()) {
                        let curved = handled(resting) || meter.each(&walked).any(|vertices| vertices.get(nth).is_some_and(handled));
                        let mut numbers: Vec<(&str, f64, Vec<f64>)> = Vec::new();
                        let along = |pick: fn(&SymbolVertex) -> f64| -> Vec<f64> { meter.each(&frames).map(|(_, vertices, _)| vertices.get(nth).map_or(0.0, pick)).collect() };
                        numbers.push(("VertexBase::xPropertyKey", resting.x, along(|vertex| vertex.x)));
                        numbers.push(("VertexBase::yPropertyKey", resting.y, along(|vertex| vertex.y)));
                        if curved {
                            let ins = turned(meter, along(|vertex| vertex.in_rotation), &along(|vertex| vertex.in_distance));
                            let outs = turned(meter, along(|vertex| vertex.out_rotation), &along(|vertex| vertex.out_distance));
                            numbers.push(("CubicDetachedVertexBase::inRotationPropertyKey", resting.in_rotation, ins));
                            numbers.push(("CubicDetachedVertexBase::inDistancePropertyKey", resting.in_distance, along(|vertex| vertex.in_distance)));
                            numbers.push(("CubicDetachedVertexBase::outRotationPropertyKey", resting.out_rotation, outs));
                            numbers.push(("CubicDetachedVertexBase::outDistancePropertyKey", resting.out_distance, along(|vertex| vertex.out_distance)));
                        }
                        for (key, rests, keyed) in meter.each(numbers) {
                            // unmetered: one for each frame, charged as the frames were landed
                            let values: Vec<(f32, V, Curve, bool)> = frames.iter().zip(keyed).map(|((at, _, curve), number)| (*at, V::Double(stored(number)), *curve, false)).collect();
                            for written in meter.each(&ids.vertices) {
                                let Some(local_id) = written.get(nth).copied() else {
                                    return Err(self.fault("a keyed `d`'s vertex with no record"));
                                };
                                places.push((local_id, keys.get(key), values.clone(), V::Double(stored(rests)), None));
                            }
                        }
                    }
                }
                _ => return Err(self.fault("a keyed property a part does not take")),
            }
            for (local_id, key, values, resting, range) in meter.each(places) {
                let aimed = match made {
                    None => Aimed::Record(local_id),
                    Some((made_idx, _, base)) => {
                        let Some(position) = local_id.checked_sub(base) else {
                            return Err(self.fault("a part animation keying an object outside its made svg"));
                        };
                        Aimed::Made { made: made_idx, position }
                    }
                };
                let played = flipped(meter, values);
                let keys = match range {
                    Some(kind) => bounded(meter, kind, played),
                    None => meter.each(played).map(|(at, value, curve)| (at, value, interpolation(curve))).collect(),
                };
                let own = (animation.puts_back() || animation.exit).then_some(resting);
                tracks.push(Track { element, object: aimed, key, keys, own });
            }
        }
        Ok(tracks)
    }

    /// The event each animation with `animationend=` fires when it ends,
    /// one of the artboard's own: written with its other events, before
    /// any timeline's interpolators take the local ids after its records.
    /// The range and the keys of `visibility` that `animation` gives
    /// `element`, drawn as `drawn`, kept for [`Self::veiled`]: none when its
    /// heading has no range and its frames key no `visibility`.
    #[allow(clippy::too_many_arguments)]
    fn veil_keyed(&mut self, board: &mut Board<'p>, viewed: &Viewed<'p>, element: &'p ElementDecl, animation: &'p Animation, drawn: Drawn, inherits: Inherits<'_>, is_exit: bool) -> Gen {
        let program = self.program;
        let Some(block) = program.keyframes.get(animation.keyframes) else {
            return Err(self.fault("an animation of no `keyframes` block"));
        };
        let meter = self.m();
        let heading = animation.heading_of(block);
        let keyed_frames = element
            .graphics_keys
            .iter()
            .find(|j| j.animation.clock == animation.clock) // unmetered: few graphics joins per element
            .map_or_else(|| animation.keyed(block), |j| j.box_frames.as_slice());
        let mut keys = Vec::new();
        for one in meter.each(keyed_frames) {
            for key in meter.each(&one.keys).filter(|key| key.property == words::VISIBILITY) {
                let value = match &key.value {
                    KeyValue::Look(Keyed::Written(shown)) => look::property(words::VISIBILITY).and_then(|property| look::written_out(meter, &program.tokens, property, element.tag.text.as_str(), shown, inherits)),
                    KeyValue::Look(Keyed::Worked(expr)) => self.frame_values.get(&(animation.keyframes, expr.span)).cloned(),
                    KeyValue::Part(_) | KeyValue::Path(_) => None,
                };
                let Some(value) = value else {
                    if self.stopped() {
                        return Ok(());
                    }
                    return Err(self.fault("a key of `visibility` that is not worked out"));
                };
                keys.push((animation.key(block, one.at), hides(&value)));
            }
        }
        if keys.is_empty() && !heading.is_some_and(crate::checked::HeadingDecl::ranged) {
            return Ok(());
        }
        let marked = |mark: Option<crate::checked::Mark>| mark.map(|mark| animation.marked(block, mark));
        let keyed = VeilKeyed {
            element,
            clock: animation.clock,
            block: block.name.text.as_str(),
            at: (viewed.decl.file, animation.span),
            infinite: animation.infinite,
            state: animation.state,
            from: marked(heading.and_then(|heading| heading.from)),
            to: marked(heading.and_then(|heading| heading.to)),
            keys,
            is_exit,
        };
        self.meter.charge(crate::emit::code::find(board.veils.len(), 1));
        board.veils.entry(drawn.at).or_default().keyed.push(keyed);
        Ok(())
    }

    /// Each layout record's `visibility`, once every record of the
    /// artboard is written. CSS's is inherited: a box takes the one it
    /// gives, else the one of the box above it, and the artboard is
    /// visible; every layout record under a box, its own and each of the
    /// compiler's, a used component's host and a picture's among them,
    /// takes the box's. A record whose box is hidden at rest holds
    /// `hidden`.
    ///
    /// A box an animation keys `visibility` on ([`Veil::keyed`]) is hidden
    /// outside its heading's range, and inside it holds its keys, and
    /// before its first key the value it takes at rest, or the keyed value
    /// above it on the same clock. Every record that takes it is keyed
    /// alike, on that animation's clock, and put back to its value at rest
    /// when an animation that plays once ends. A box that gives
    /// `visibility` takes no keyed value from above it. One keyed on two
    /// clocks, its own and one above it, is refused
    /// (`keyframes.heading_overlap`).
    pub(super) fn veiled(&mut self, board: &mut Board<'p>, keys: &Keys) -> Gen {
        if board.veils.is_empty() {
            return Ok(());
        }
        let parent_key = keys.get("ComponentBase::parentIdPropertyKey");
        let layout = keys.get("LayoutCssStyleBase");
        let key = keys.get(look::VISIBILITY_KEY);
        let count = board.records.len();
        self.meter.charge(count);
        // Each record's box above it, read once: a record that names a
        // later one as its parent is at the top.
        let parents: Vec<Option<usize>> = board
            .records
            .iter()
            .enumerate()
            .map(|(at, record)| {
                record.properties.iter().find(|property| property.key == parent_key).and_then(|property| match property.value {
                    V::Uint(parent) => usize::try_from(parent).ok().filter(|parent| *parent < at),
                    _ => None,
                })
            })
            .collect(); // unmetered: charged above, one for each record and its properties as written
        let mut rest = vec![false; count];
        let mut keyed: Vec<Vec<usize>> = vec![Vec::new(); count]; // unmetered: charged above by count
        let mut veiled: Vec<Veiled<'p>> = Vec::new();
        let mut veils = core::mem::take(&mut board.veils);
        for at in self.m().each(0..count) {
            let parent = parents.get(at).copied().flatten();
            let above_rest = parent.and_then(|parent| rest.get(parent).copied()).unwrap_or(false);
            let above_keyed: Vec<usize> = parent.and_then(|parent| keyed.get(parent)).cloned().unwrap_or_default();
            let own = u32::try_from(at).ok().and_then(|local_id| veils.remove(&local_id));
            let (resting, keying) = match own {
                None => (above_rest, above_keyed),
                Some(veil) => {
                    let resting = veil.given.unwrap_or(above_rest);
                    let inherited: &[usize] = if veil.given.is_some() { &[] } else { &above_keyed };
                    let keying = if veil.keyed.is_empty() {
                        self.m().each(inherited).copied().collect()
                    } else {
                        let mut active: Vec<usize> = Vec::new();
                        for own in self.m().each(veil.keyed) {
                            let mut same_clock = None;
                            for &above_idx in self.m().each(inherited) {
                                let Some(above) = veiled.get(above_idx) else { continue };
                                if above.clock == own.clock {
                                    same_clock = Some(above_idx);
                                } else if !(above.state.is_some() && own.state.is_some()) {
                                    let (first, second) = (above.block, own.block);
                                    self.at = own.at;
                                    let message = format!(
                                        "`{}` of this `{}` is keyed twice: by `{first}` on an element around it and by `{second}` here, which play on two clocks",
                                        words::VISIBILITY,
                                        own.element.tag.text
                                    );
                                    return Err(self.refuse_here(ids::KEYFRAMES_HEADING_OVERLAP, message, ids::KEYFRAMES_HEADING_OVERLAP.remedy()));
                                }
                            }
                            let above = same_clock.and_then(|idx| veiled.get(idx));
                            let holds = veil_holds(self.m(), &own, resting, above);
                            veiled.push(Veiled { element: own.element, clock: own.clock, block: own.block, infinite: own.infinite, state: own.state, holds, is_exit: own.is_exit });
                            active.push(veiled.len().saturating_sub(1));
                        }
                        for &above_idx in self.m().each(inherited) {
                            let Some(above) = veiled.get(above_idx) else { continue };
                            if above.state.is_some() && !active.iter().any(|&idx| veiled.get(idx).is_some_and(|one| one.clock == above.clock)) { // unmetered: charged as each was pushed
                                active.push(above_idx);
                            }
                        }
                        active
                    };
                    (resting, keying)
                }
            };
            if let Some(slot) = rest.get_mut(at) {
                *slot = resting;
            }
            if let Some(slot) = keyed.get_mut(at) {
                *slot = keying;
            }
        }
        // Each layout record takes its box's.
        let mut motions: Vec<Motion<'p>> = Vec::new();
        for at in self.m().each(0..count) {
            let is_layout = board.records.get(at).is_some_and(|record| record.type_key == layout);
            let Some(owner) = parents.get(at).copied().flatten().filter(|_| is_layout) else { continue };
            let Ok(local_id) = u32::try_from(at) else { continue };
            let resting = rest.get(owner).copied().unwrap_or(false);
            if resting {
                board.put_drawn(local_id, key, V::Uint(primer_plan::property::look::HIDDEN));
            }
            let Some(active) = keyed.get(owner) else { continue };
            let word = |hidden: bool| V::Uint(if hidden { primer_plan::property::look::HIDDEN } else { primer_plan::property::look::VISIBLE });
            for &index in self.m().each(active) {
                let Some(one) = veiled.get(index) else { continue };
                let holds = self.m().each(&one.holds).map(|(frame, hidden)| (*frame, word(*hidden), KeyFrameInterpolation::Hold)).collect();
                let track = Track { element: one.element, object: Aimed::Record(local_id), key, keys: holds, own: (!one.infinite && one.state.is_none()).then(|| word(resting)) };
                match self.m().each(motions.iter_mut()).find(|motion| motion.clock == one.clock && motion.state == one.state) {
                    Some(motion) => motion.tracks.push(track),
                    None => motions.push(Motion {
                        clock: one.clock,
                        joined: true,
                        authored_block: None,
                        duration: 0.0,
                        delay: 0.0,
                        infinite: one.infinite,
                        alternate: false,
                        work: None,
                        // Joined: only its tracks are kept, on the player's or
                        // state's timeline, its rate and speed among them; its
                        // keys are at the player's frames (`Animation::marked`).
                        fps: 1000.0,
                        speed: 1.0,
                        quantize: false,
                        tracks: vec![track],
                        haptics: Vec::new(),
                        haptic_owner: None,
                        ends: None,
                        cue: None,
                        state: one.state,
                        follow: None,
                        made_arm: None,
                        made_player: false,
                    }),
                }
            }
        }
        board.motions.extend(motions);
        // Elements made by command (`board.made`) inherit `visibility` from
        // their parent made element (`made_parent`, covering both `Under`
        // children and nested `Arm` roots inside a made element) or their
        // scene-file holder (`parent`), overridden by their own `visibility`
        // in `veils`. Regular/animator `visibility` keying inherits along
        // `made_parent` (and from a scene-file `parent`), pushing joined
        // `Aimed::Made` tracks onto `board.motions`; exit `visibility` keying
        // inherits only along the `MadeAt::Under` chain of the same leaving
        // root and pushes onto `one.exit_joined`.
        let mut made_rest: Vec<bool> = Vec::with_capacity(board.made.len());
        let mut made_keyed_exit: Vec<Vec<usize>> = Vec::with_capacity(board.made.len());
        let mut made_keyed_normal: Vec<Vec<usize>> = Vec::with_capacity(board.made.len());
        let mut made_veil_motions: Vec<Motion<'p>> = Vec::new();
        let word = |hidden: bool| V::Uint(if hidden { primer_plan::property::look::HIDDEN } else { primer_plan::property::look::VISIBLE });
        for (made_idx, one) in self.m().each(board.made.iter_mut().enumerate()) {
            let above_rest = match one.made_parent {
                Some(made) => made_rest.get(made).copied().unwrap_or(false),
                None => usize::try_from(one.parent).ok().and_then(|parent| rest.get(parent).copied()).unwrap_or(false),
            };
            let above_exit: Vec<usize> = match one.at {
                super::MadeAt::Under { made, .. } => made_keyed_exit.get(made).cloned().unwrap_or_default(),
                super::MadeAt::Top { .. } | super::MadeAt::Arm(_) => Vec::new(),
            };
            let above_normal: Vec<usize> = match one.made_parent {
                Some(made) => made_keyed_normal.get(made).cloned().unwrap_or_default(),
                None => usize::try_from(one.parent).ok().and_then(|parent| keyed.get(parent)).cloned().unwrap_or_default(),
            };
            let own = veils.remove(&one.base);
            let (resting, keying_exit, keying_normal) = match own {
                None => (above_rest, above_exit, above_normal),
                Some(veil) => {
                    let resting = veil.given.unwrap_or(above_rest);
                    let inh_exit: &[usize] = if veil.given.is_some() { &[] } else { &above_exit };
                    let inh_normal: &[usize] = if veil.given.is_some() { &[] } else { &above_normal };
                    let mut own_exit = Vec::new();
                    let mut own_normal = Vec::new();
                    for item in self.m().each(veil.keyed) {
                        if item.is_exit {
                            own_exit.push(item);
                        } else {
                            own_normal.push(item);
                        }
                    }
                    let next_exit = if own_exit.is_empty() {
                        self.m().each(inh_exit).copied().collect()
                    } else {
                        let mut active: Vec<usize> = Vec::new();
                        for own in self.m().each(own_exit) {
                            let mut same_clock = None;
                            for &above_idx in self.m().each(inh_exit) {
                                let Some(above) = veiled.get(above_idx) else { continue };
                                if above.clock == own.clock {
                                    same_clock = Some(above_idx);
                                } else {
                                    let (first, second) = (above.block, own.block);
                                    self.at = own.at;
                                    let message = format!(
                                        "`{}` of this `{}` is keyed twice: by `{first}` on an element around it and by `{second}` here, which play on two clocks",
                                        words::VISIBILITY,
                                        own.element.tag.text
                                    );
                                    return Err(self.refuse_here(ids::KEYFRAMES_HEADING_OVERLAP, message, ids::KEYFRAMES_HEADING_OVERLAP.remedy()));
                                }
                            }
                            let above = same_clock.and_then(|idx| veiled.get(idx));
                            let holds = veil_holds(self.m(), &own, resting, above);
                            veiled.push(Veiled { element: own.element, clock: own.clock, block: own.block, infinite: own.infinite, state: own.state, holds, is_exit: true });
                            active.push(veiled.len().saturating_sub(1));
                        }
                        active
                    };
                    let next_normal = if own_normal.is_empty() {
                        self.m().each(inh_normal).copied().collect()
                    } else {
                        let mut active: Vec<usize> = Vec::new();
                        for own in self.m().each(own_normal) {
                            let mut same_clock = None;
                            for &above_idx in self.m().each(inh_normal) {
                                let Some(above) = veiled.get(above_idx) else { continue };
                                if above.clock == own.clock {
                                    same_clock = Some(above_idx);
                                } else if !(above.state.is_some() && own.state.is_some()) {
                                    let (first, second) = (above.block, own.block);
                                    self.at = own.at;
                                    let message = format!(
                                        "`{}` of this `{}` is keyed twice: by `{first}` on an element around it and by `{second}` here, which play on two clocks",
                                        words::VISIBILITY,
                                        own.element.tag.text
                                    );
                                    return Err(self.refuse_here(ids::KEYFRAMES_HEADING_OVERLAP, message, ids::KEYFRAMES_HEADING_OVERLAP.remedy()));
                                }
                            }
                            let above = same_clock.and_then(|idx| veiled.get(idx));
                            let holds = veil_holds(self.m(), &own, resting, above);
                            veiled.push(Veiled { element: own.element, clock: own.clock, block: own.block, infinite: own.infinite, state: own.state, holds, is_exit: false });
                            active.push(veiled.len().saturating_sub(1));
                        }
                        for &above_idx in self.m().each(inh_normal) {
                            let Some(above) = veiled.get(above_idx) else { continue };
                            if above.state.is_some() && !active.iter().any(|&idx| veiled.get(idx).is_some_and(|one| one.clock == above.clock)) { // unmetered: charged as each was pushed
                                active.push(above_idx);
                            }
                        }
                        active
                    };
                    (resting, next_exit, next_normal)
                }
            };
            made_rest.push(resting);
            if resting {
                for object in self.m().each(&mut one.description.objects) {
                    if object.type_key != layout {
                        continue;
                    }
                    self.meter.charge(object.constants.len().saturating_add(1));
                    let hidden = element::Held::Value(V::Uint(primer_plan::property::look::HIDDEN));
                    match object.constants.iter_mut().find(|constant| constant.key == key) { // unmetered: charged above
                        Some(constant) => constant.value = hidden,
                        None => object.constants.push(element::Constant { key, value: hidden }),
                    }
                }
            }
            for &index in self.m().each(&keying_exit) {
                let Some(entry) = veiled.get(index) else { continue };
                let holds: Vec<(f32, V, KeyFrameInterpolation)> =
                    self.m().each(&entry.holds).map(|(frame, hidden)| (*frame, word(*hidden), KeyFrameInterpolation::Hold)).collect();
                let mut vis_tracks = Vec::new();
                for (pos, object) in self.m().each(one.description.objects.iter().enumerate()) {
                    if object.type_key != layout {
                        continue;
                    }
                    let Ok(position) = u32::try_from(pos) else { continue };
                    vis_tracks.push(MadeExitTrack { position, key, keys: holds.clone(), resting: Some(word(resting)) });
                }
                if !vis_tracks.is_empty() {
                    one.exit_joined.push((entry.clock, vis_tracks));
                }
            }
            for &index in self.m().each(&keying_normal) {
                let Some(entry) = veiled.get(index) else { continue };
                let holds: Vec<(f32, V, KeyFrameInterpolation)> =
                    self.m().each(&entry.holds).map(|(frame, hidden)| (*frame, word(*hidden), KeyFrameInterpolation::Hold)).collect();
                for (pos, object) in self.m().each(one.description.objects.iter().enumerate()) {
                    if object.type_key != layout {
                        continue;
                    }
                    let Ok(position) = u32::try_from(pos) else { continue };
                    let track = Track {
                        element: entry.element,
                        object: Aimed::Made { made: made_idx, position },
                        key,
                        keys: holds.clone(),
                        own: (!entry.infinite && entry.state.is_none()).then(|| word(resting)),
                    };
                    match self.m().each(made_veil_motions.iter_mut()).find(|motion| motion.clock == entry.clock && motion.state == entry.state) {
                        Some(motion) => motion.tracks.push(track),
                        None => made_veil_motions.push(Motion {
                            clock: entry.clock,
                            joined: true,
                            authored_block: None,
                            duration: 0.0,
                            delay: 0.0,
                            infinite: entry.infinite,
                            alternate: false,
                            work: None,
                            fps: 1000.0,
                            speed: 1.0,
                            quantize: false,
                            tracks: vec![track],
                            haptics: Vec::new(),
                            haptic_owner: None,
                            ends: None,
                            cue: None,
                            state: entry.state,
                            follow: None,
                            made_arm: None,
                            made_player: false,
                        }),
                    }
                }
            }
            made_keyed_exit.push(keying_exit);
            made_keyed_normal.push(keying_normal);
        }
        board.motions.extend(made_veil_motions);
        Ok(())
    }

    /// Clocks of non-stated, non-recording motions that run on the command
    /// route (any clock whose player is made by command, or that has any track
    /// targeting a made element).
    pub(super) fn command_motion_clocks(&self, board: &Board<'p>, recording_root: Option<&'p Animation>) -> HashSet<usize> {
        let recording_clock = recording_root.map(|root| root.clock);
        let mut clocks = HashSet::new();
        for motion in self.m().each(&board.motions) {
            if motion.state.is_some() || recording_clock == Some(motion.clock) {
                continue;
            }
            if motion.made_player || motion.uses_made() {
                clocks.insert(motion.clock);
            }
        }
        clocks
    }

    /// Whether `board` has at least one time-based (non-follow, non-recording)
    /// animation staying on the scene-file route, which therefore needs a
    /// `StateMachineBase` on the artboard.
    pub(super) fn has_file_time_motion(&self, board: &Board<'p>, command_clocks: &HashSet<usize>, recording_root: Option<&'p Animation>) -> bool {
        let recording_clock = recording_root.map(|root| root.clock);
        self.m().each(&board.motions).any(|motion| {
            !motion.joined
                && motion.state.is_none()
                && motion.follow.is_none()
                && recording_clock != Some(motion.clock)
                && !command_clocks.contains(&motion.clock)
        })
    }

    pub(super) fn ending_events(&mut self, board: &mut Board<'p>, keys: &Keys, animator: Option<&'p AnimatorDecl>, command_clocks: &HashSet<usize>) {
        let (event, parent, name) = (keys.get("EventBase"), keys.get("ComponentBase::parentIdPropertyKey"), keys.get("ComponentBase::namePropertyKey"));
        let mut motions = core::mem::take(&mut board.motions);
        for motion in self.m().each(motions.iter_mut()) {
            if command_clocks.contains(&motion.clock) {
                continue;
            }
            if let Some((named, fired)) = motion.ends.as_mut() {
                *fired = Some(board.push(event, vec![property(parent, V::Uint(0)), property(name, V::String(named.clone()))]));
            }
            if let Some(cue) = motion.cue.as_mut() {
                cue.fired = Some(board.push(event, vec![property(parent, V::Uint(0)), property(name, V::String(cue.event.clone()))]));
            }
        }
        board.motions = motions;
        // And each state of its `animator` that runs an action as it
        // starts, by the name it is heard by ([`state_event`]).
        if board.animator_by_command {
            return;
        }
        let Some(animator) = animator else { return };
        for (layer, one) in self.m().each(animator.layers.iter().enumerate()) {
            for (place, _) in self.m().each(one.states.iter().enumerate()).filter(|(_, state)| state.entered.is_some()) {
                let named = state_event(layer, place);
                self.meter.charge(named.len());
                let fired = board.push(event, vec![property(parent, V::Uint(0)), property(name, V::String(named))]);
                board.entered.push(((layer, place), fired));
            }
        }
    }

    /// Each `AnimationFollow` record for a timeline-driven animation,
    /// attached to the artboard (`parentId = 0`) before `Emit::played` and
    /// `Emit::motions` so timeline interpolator ids count past them. Its
    /// `animationId` is filled in by [`Self::motions`] once the timelines
    /// are ordered.
    pub(super) fn follow_records(&mut self, board: &mut Board<'p>, keys: &Keys, command_clocks: &HashSet<usize>) -> Gen {
        let parent = keys.get("ComponentBase::parentIdPropertyKey");
        let animation_id = keys.get("AnimationFollowBase::animationIdPropertyKey");
        let source_id = keys.get("AnimationFollowBase::sourceIdPropertyKey");
        let axis = keys.get("AnimationFollowBase::axisPropertyKey");
        let range_unit = keys.get("AnimationFollowBase::rangeUnitPropertyKey");
        let range_start = keys.get("AnimationFollowBase::rangeStartPropertyKey");
        let range_end = keys.get("AnimationFollowBase::rangeEndPropertyKey");
        let follow_type = keys.get("AnimationFollowBase");
        let mut motions = core::mem::take(&mut board.motions);
        for motion in self.m().each(motions.iter_mut()) {
            if motion.joined || command_clocks.contains(&motion.clock) {
                continue;
            }
            let Some(follow) = motion.follow.as_mut() else { continue };
            if matches!(follow.axis, FollowAxis::Presentation | FollowAxis::PresentationCover) {
                continue;
            }
            let Some(source) = board.follow_sources.get(&follow.source).copied() else {
                if board.made_follow_sources.contains_key(&follow.source) || self.stopped() {
                    continue;
                }
                return Err(self.fault("a followed animation whose source has no constraint or drag source"));
            };
            let record = board.push(
                follow_type,
                vec![
                    property(parent, V::Uint(0)),
                    property(animation_id, V::Uint(0)),
                    property(source_id, V::Uint(source)),
                    property(axis, V::Uint(follow.axis.wire())),
                    property(range_unit, V::Uint(follow.unit.wire())),
                    property(range_start, V::Double(follow.range_start)),
                    property(range_end, V::Double(follow.range_end)),
                ],
            );
            follow.record = Some(record);
        }
        board.motions = motions;
        Ok(())
    }

    /// Reserve or reuse a plan [`ObjectId`] on `component` pointing to the
    /// scene-file record `local_id` for a command-route follow motion.
    fn file_object_for(&mut self, board: &mut Board<'p>, component: ComponentId, local_id: u32) -> ObjectId {
        self.meter.charge(board.objects.len().saturating_add(1));
        if let Some(existing) = board.objects.iter().find(|one| one.local_id == local_id) { // unmetered: charged above
            return existing.object;
        }
        let object = self.b.object(component, "");
        board.objects.push(ObjectAddress { object, local_id });
        object
    }

    /// Lower one command-route follow motion into its parentless definition
    /// parts (`LinearAnimation`, `KeyedObject`, `KeyedProperty`, `KeyFrame`,
    /// any `KeyFrameInterpolator`, and `AnimationFollow`) and target slots.
    #[allow(clippy::too_many_arguments)]
    fn build_command_follow(
        &mut self,
        keys: &Keys,
        component: ComponentId,
        arm: Option<ArmId>,
        name: &str,
        (fps, speed, quantize): (f32, f32, bool),
        duration: f32,
        work: Option<(f32, f32)>,
        follow: &FollowLink,
        source: PendingFollowRef,
        tracks: &[(PendingFollowRef, u16, &[(f32, V, KeyFrameInterpolation)])],
        haptic: Option<(PendingFollowRef, &[HapticBeat])>,
    ) -> Result<PendingFollow, Stop> {
        let mut targets: Vec<PendingFollowRef> = Vec::new();
        let mut played: Vec<(u32, Vec<KeyedProperty>)> = Vec::new();
        let mut object_ids: HashMap<String, u32> = HashMap::new();
        for (place, (target, prop_key, track_keys)) in self.m().each(tracks.iter().enumerate()) {
            self.meter.charge(targets.len().saturating_add(1));
            let slot = match targets.iter().position(|existing| existing == target) { // unmetered: charged above
                Some(idx) => u32::try_from(idx).unwrap_or(u32::MAX),
                None => {
                    let idx = u32::try_from(targets.len()).unwrap_or(u32::MAX);
                    targets.push(*target);
                    idx
                }
            };
            object_ids.insert(format!("s{slot}"), slot);
            let id = format!("{name}.{place}");
            let mut key_frames = Vec::new();
            let mut value_type = KeyedPropertyValueType::Number;
            for (nth, (at, value, curve)) in self.m().each(track_keys.iter().enumerate()) {
                let Some(key) = key_frame(format!("{id}.{nth}"), *at, value, curve.clone()) else {
                    return Err(self.fault("an animation that keys a property that is no number or color"));
                };
                value_type = key.value_type.clone();
                key_frames.push(key);
            }
            let mix_behavior = if matches!(value_type, KeyedPropertyValueType::Uint | KeyedPropertyValueType::Boolean) {
                KeyedPropertyMixBehavior::Discrete
            } else {
                KeyedPropertyMixBehavior::Interpolate
            };
            let keyed = KeyedProperty { id, property_key: *prop_key, value_type, mix_behavior, key_frames };
            self.meter.charge(played.len().saturating_add(1));
            match played.iter_mut().find(|(existing, _)| *existing == slot) { // unmetered: charged above
                Some((_, properties)) => properties.push(keyed),
                None => played.push((slot, vec![keyed])),
            }
        }
        if let Some((owner_ref, beats)) = haptic
            && !beats.is_empty()
        {
            self.meter.charge(targets.len().saturating_add(1));
            let slot = match targets.iter().position(|existing| *existing == owner_ref) { // unmetered: charged above
                Some(idx) => u32::try_from(idx).unwrap_or(u32::MAX),
                None => {
                    let idx = u32::try_from(targets.len()).unwrap_or(u32::MAX);
                    targets.push(owner_ref);
                    idx
                }
            };
            object_ids.insert(format!("s{slot}"), slot);
            let keyed = haptic_keyed_property(self.m(), name, beats);
            self.meter.charge(played.len().saturating_add(1));
            match played.iter_mut().find(|(existing, _)| *existing == slot) { // unmetered: charged above
                Some((_, properties)) => properties.push(keyed),
                None => played.push((slot, vec![keyed])),
            }
        }
        let keyed_objects: Vec<KeyedObject> = played
            .into_iter() // unmetered: charged as each was keyed
            .map(|(slot, keyed_properties)| KeyedObject {
                id: format!("{name}.s{slot}"),
                object_key: format!("s{slot}"),
                keyed_properties,
            })
            .collect();
        let snapshot = AnimationGraphSnapshot {
            linear_animations: vec![LinearAnimation {
                id: name.to_owned(),
                name: Some(name.to_owned()),
                artboard_id: None,
                fps,
                duration,
                speed,
                loop_value: 0,
                enable_work_area: work.map(|_| true),
                work_start: work.map(|(start, _)| start),
                work_end: work.map(|(_, end)| end),
                quantize: quantize.then_some(true),
                keyed_objects,
            }],
            state_machines: Vec::new(),
        };
        let built = match build_animation_graph_runtime_objects(&snapshot, &object_ids) {
            Ok(built) => built,
            Err(error) => return Err(self.fault(&format!("a follow animation's records could not be built: {} at {}", error.code, error.path))),
        };
        self.meter.charge(built.objects.len().saturating_mul(3));
        let known: BTreeSet<&str> = built.objects.iter().map(|object| object.object_key.as_str()).collect(); // unmetered: charged above
        let orderable: Vec<OrderableRuntimeObject> = built
            .objects
            .iter() // unmetered: charged above
            .map(|object| OrderableRuntimeObject {
                object_key: object.object_key.clone(),
                stable_sort_key: object.stable_sort_key.clone(),
                record: RuntimeObjectRecord {
                    type_key: object.type_key,
                    properties: object.properties.clone(),
                },
                dependencies: object
                    .dependencies
                    .iter() // unmetered: charged above
                    .filter(|dependency| known.contains(dependency.target_key.as_str()))
                    .map(|dependency| ObjectDependency { target_key: dependency.target_key.clone(), reason: dependency.reason })
                    .collect(),
            })
            .collect(); // unmetered: charged above
        let ordered = match order_runtime_objects(&orderable) {
            Ok(ordered) => ordered,
            Err(error) => return Err(self.fault(&format!("a follow animation's records could not be ordered: {error}"))),
        };
        let parent_key = keys.get("ComponentBase::parentIdPropertyKey");
        let animation_key = keys.get("LinearAnimationBase");
        let interpolator_key = keys.get("InterpolatingKeyFrameBase::interpolatorIdPropertyKey");
        let spring_type = keys.get("SpringInterpolatorBase");
        let spring_bounce_key = keys.get("SpringInterpolatorBase::bouncePropertyKey");
        let mut spring_bounces: HashMap<&str, f32> = HashMap::new();
        for anim in &snapshot.linear_animations { // unmetered: single animation
            for ko in &anim.keyed_objects {
                for kp in &ko.keyed_properties {
                    for kf in &kp.key_frames {
                        if let Some(KeyFrameInterpolation::Spring { strength }) = kf.interpolation {
                            spring_bounces.insert(kf.id.as_str(), strength);
                        }
                    }
                }
            }
        }
        let mut interpolators: HashMap<String, usize> = HashMap::new();
        let mut animation: Option<u32> = None;
        for (pos, object) in self.m().each(ordered.iter().enumerate()) {
            if object.object_key.contains("/interpolator/") {
                interpolators.insert(object.object_key.clone(), pos);
            }
            if object.record.type_key == animation_key && animation.is_none() {
                animation = Some(u32::try_from(pos).unwrap_or(u32::MAX));
            }
        }
        let Some(animation) = animation else {
            return Err(self.fault("a command-route follow definition with no linear animation"));
        };
        let mut parts: Vec<PendingFollowPart> = Vec::with_capacity(ordered.len().saturating_add(1));
        for object in self.m().each(&ordered) {
            let named_interp = object.dependencies.iter().find_map(|dependency| interpolators.get(&dependency.target_key).copied()); // unmetered: a key's few dependencies
            let mut constants = Vec::with_capacity(object.record.properties.len());
            let mut wrote_interp = false;
            let bounce_override = (object.record.type_key == spring_type)
                .then(|| object.object_key.rsplit_once("/interpolator/").and_then(|(_, fid)| spring_bounces.get(fid).copied()))
                .flatten();
            for one in &object.record.properties { // unmetered: charged as ordered
                if one.key == parent_key {
                    continue;
                }
                if one.key == spring_bounce_key
                    && let Some(bounce) = bounce_override
                {
                    constants.push((one.key, element::Held::Value(V::Double(bounce))));
                } else if one.key == interpolator_key
                    && let Some(interp_pos) = named_interp
                {
                    constants.push((one.key, element::Held::Object(interp_pos)));
                    wrote_interp = true;
                } else {
                    constants.push((one.key, element::Held::Value(one.value.clone())));
                }
            }
            if !wrote_interp
                && let Some(interp_pos) = named_interp
            {
                constants.push((interpolator_key, element::Held::Object(interp_pos)));
            }
            parts.push(PendingFollowPart { kind: object.record.type_key, constants });
        }
        parts.push(PendingFollowPart {
            kind: keys.get("AnimationFollowBase"),
            constants: vec![
                (keys.get("AnimationFollowBase::axisPropertyKey"), element::Held::Value(V::Uint(follow.axis.wire()))),
                (keys.get("AnimationFollowBase::rangeUnitPropertyKey"), element::Held::Value(V::Uint(follow.unit.wire()))),
                (keys.get("AnimationFollowBase::rangeStartPropertyKey"), element::Held::Value(V::Double(follow.range_start))),
                (keys.get("AnimationFollowBase::rangeEndPropertyKey"), element::Held::Value(V::Double(follow.range_end))),
            ],
        });
        Ok(PendingFollow { component, arm, animation, source, targets, parts })
    }

    /// Resolve a track's target (`Aimed`) into a command-route target slot,
    /// deduplicating in `targets` and inserting `"s{slot}" => slot` into
    /// `object_ids`.
    fn command_target_slot(
        &mut self,
        board: &mut Board<'p>,
        component: ComponentId,
        styles: &BTreeMap<u32, u32>,
        aimed: Aimed,
        targets: &mut Vec<PendingMotionTarget>,
        object_ids: &mut HashMap<String, u32>,
    ) -> Result<u32, Stop> {
        let target = match aimed {
            Aimed::Made { made, position } => PendingMotionTarget::Made { made, position },
            Aimed::Record(local_id) => PendingMotionTarget::File(self.file_object_for(board, component, local_id)),
            Aimed::StyleOf(at) => {
                let Some(&local_id) = styles.get(&at) else {
                    return Err(self.fault("an animation that keys the layout style of no box"));
                };
                PendingMotionTarget::File(self.file_object_for(board, component, local_id))
            }
        };
        self.meter.charge(targets.len().saturating_add(1));
        let slot = match targets.iter().position(|existing| *existing == target) { // unmetered: charged above
            Some(idx) => u32::try_from(idx).unwrap_or(u32::MAX),
            None => {
                let idx = u32::try_from(targets.len()).unwrap_or(u32::MAX);
                targets.push(target);
                idx
            }
        };
        object_ids.insert(format!("s{slot}"), slot);
        Ok(slot)
    }

    /// Lower a command-route `StateMachine` + `LinearAnimation`s + `Event`s
    /// into a [`PendingMotion`]: parentless definition parts (`Event`s first,
    /// then ordered `LinearAnimation`s + `Interpolator`s + `StateMachine`
    /// parts), rewriting `animationId`, `eventId`, and `interpolatorId` to
    /// `Held::Object(part_pos)`.
    #[allow(clippy::too_many_arguments)]
    fn build_command_graph(
        &mut self,
        keys: &Keys,
        component: ComponentId,
        arm: Option<ArmId>,
        events: &[String],
        targets: Vec<PendingMotionTarget>,
        timelines: Vec<LinearAnimation>,
        state_machine: StateMachine,
        object_ids: &HashMap<String, u32>,
        layer_extra: &[Vec<(u16, V)>],
    ) -> Result<PendingMotion, Stop> {
        let snapshot = AnimationGraphSnapshot {
            linear_animations: timelines,
            state_machines: vec![state_machine],
        };
        let built = match build_animation_graph_runtime_objects(&snapshot, object_ids) {
            Ok(built) => built,
            Err(error) => return Err(self.fault(&format!("a command motion's records could not be built: {} at {}", error.code, error.path))),
        };
        self.meter.charge(built.objects.len().saturating_mul(3));
        let known: BTreeSet<&str> = built.objects.iter().map(|object| object.object_key.as_str()).collect(); // unmetered: charged above
        let orderable: Vec<OrderableRuntimeObject> = built
            .objects
            .iter() // unmetered: charged above
            .map(|object| OrderableRuntimeObject {
                object_key: object.object_key.clone(),
                stable_sort_key: object.stable_sort_key.clone(),
                record: RuntimeObjectRecord {
                    type_key: object.type_key,
                    properties: object.properties.clone(),
                },
                dependencies: object
                    .dependencies
                    .iter() // unmetered: charged above
                    .filter(|dependency| known.contains(dependency.target_key.as_str()))
                    .map(|dependency| ObjectDependency { target_key: dependency.target_key.clone(), reason: dependency.reason })
                    .collect(),
            })
            .collect(); // unmetered: charged above
        let ordered = match order_runtime_objects(&orderable) {
            Ok(ordered) => ordered,
            Err(error) => return Err(self.fault(&format!("a command motion's records could not be ordered: {error}"))),
        };
        let event_offset = events.len();
        let parent_key = keys.get("ComponentBase::parentIdPropertyKey");
        let name_key = keys.get("ComponentBase::namePropertyKey");
        let sm_comp_name_key = keys.get("StateMachineComponentBase::namePropertyKey");
        let event_type = keys.get("EventBase");
        let linear_anim_type = keys.get("LinearAnimationBase");
        let state_machine_type = keys.get("StateMachineBase");
        let sm_number_type = keys.get("StateMachineNumberBase");
        let keyframe_interp_key = keys.get("InterpolatingKeyFrameBase::interpolatorIdPropertyKey");
        let transition_interp_key = keys.get("StateTransitionBase::interpolatorIdPropertyKey");
        let anim_state_id_key = keys.get("AnimationStateBase::animationIdPropertyKey");
        let fire_event_id_key = keys.get("StateMachineFireEventBase::eventIdPropertyKey");
        let spring_type = keys.get("SpringInterpolatorBase");
        let spring_bounce_key = keys.get("SpringInterpolatorBase::bouncePropertyKey");
        let mut spring_bounces: HashMap<&str, f32> = HashMap::new();
        for anim in &snapshot.linear_animations { // unmetered: charged via snapshot
            for ko in &anim.keyed_objects {
                for kp in &ko.keyed_properties {
                    for kf in &kp.key_frames {
                        if let Some(KeyFrameInterpolation::Spring { strength }) = kf.interpolation {
                            spring_bounces.insert(kf.id.as_str(), strength);
                        }
                    }
                }
            }
        }

        let mut interpolators: HashMap<String, usize> = HashMap::new();
        let mut linear_anim_positions: Vec<usize> = Vec::new();
        let mut machine_pos: Option<u32> = None;
        let mut inputs: Vec<(String, u32)> = Vec::new();
        let mut triggers: Vec<(String, u32)> = Vec::new();
        for (pos, object) in self.m().each(ordered.iter().enumerate()) {
            let shifted = pos.saturating_add(event_offset);
            if object.object_key.contains("/interpolator/") {
                interpolators.insert(object.object_key.clone(), shifted);
            }
            if object.record.type_key == linear_anim_type {
                linear_anim_positions.push(shifted);
            }
            if object.record.type_key == state_machine_type && machine_pos.is_none() {
                machine_pos = Some(u32::try_from(shifted).unwrap_or(u32::MAX));
            }
            if object.record.type_key == sm_number_type
                && let Some(V::String(input_name)) = object.record.properties.iter().find(|one| one.key == sm_comp_name_key).map(|one| &one.value) // unmetered: an input's few properties
            {
                inputs.push((input_name.clone(), u32::try_from(shifted).unwrap_or(u32::MAX)));
            }
            if object.record.type_key == TYPE_STATE_MACHINE_TRIGGER
                && let Some(V::String(trig_name)) = object.record.properties.iter().find(|one| one.key == sm_comp_name_key).map(|one| &one.value) // unmetered: a trigger's few properties
            {
                triggers.push((trig_name.clone(), u32::try_from(shifted).unwrap_or(u32::MAX)));
            }
        }
        let Some(definition) = machine_pos else {
            return Err(self.fault("a command-route motion definition with no state machine"));
        };
        let mut parts: Vec<PendingMotionPart> = Vec::with_capacity(event_offset.saturating_add(ordered.len()));
        for event_name in self.m().each(events) {
            parts.push(PendingMotionPart {
                kind: event_type,
                constants: vec![(name_key, element::Held::Value(V::String(event_name.clone())))],
            });
        }
        let mut layer_cursor: usize = 0;
        for object in self.m().each(&ordered) {
            let named_interp = object.dependencies.iter().find_map(|dependency| interpolators.get(&dependency.target_key).copied()); // unmetered: a record's few dependencies
            let mut constants = Vec::with_capacity(object.record.properties.len());
            let mut wrote_interp = false;
            let bounce_override = (object.record.type_key == spring_type)
                .then(|| object.object_key.rsplit_once("/interpolator/").and_then(|(_, fid)| spring_bounces.get(fid).copied()))
                .flatten();
            for one in &object.record.properties { // unmetered: charged as ordered
                if one.key == parent_key {
                    continue;
                }
                if one.key == spring_bounce_key
                    && let Some(bounce) = bounce_override
                {
                    constants.push((one.key, element::Held::Value(V::Double(bounce))));
                } else if (one.key == keyframe_interp_key || one.key == transition_interp_key)
                    && let Some(interp_pos) = named_interp
                {
                    constants.push((one.key, element::Held::Object(interp_pos)));
                    wrote_interp = true;
                } else if (one.key == anim_state_id_key || one.key == PROP_BLEND_ANIMATION_ID)
                    && let V::Uint(anim_idx) = one.value
                {
                    let Some(&anim_pos) = linear_anim_positions.get(anim_idx as usize) else {
                        return Err(self.fault("a command-route animation state referencing a missing timeline"));
                    };
                    constants.push((one.key, element::Held::Object(anim_pos)));
                } else if one.key == fire_event_id_key
                    && let V::Uint(ev_pos) = one.value
                {
                    constants.push((one.key, element::Held::Object(ev_pos as usize)));
                } else {
                    constants.push((one.key, element::Held::Value(one.value.clone())));
                }
            }
            if !wrote_interp
                && let Some(interp_pos) = named_interp
            {
                constants.push((keyframe_interp_key, element::Held::Object(interp_pos)));
            }
            if object.record.type_key == TYPE_STATE_MACHINE_LAYER {
                if let Some(extra) = layer_extra.get(layer_cursor) {
                    for (k, v) in extra {
                        constants.push((*k, element::Held::Value(v.clone())));
                    }
                }
                layer_cursor = layer_cursor.saturating_add(1);
            }
            parts.push(PendingMotionPart { kind: object.record.type_key, constants });
        }
        Ok(PendingMotion {
            component,
            arm,
            definition,
            targets,
            inputs,
            triggers,
            has_events: !events.is_empty(),
            parts,
        })
    }

    /// Lower one recording component's root `keyframes` timeline into a
    /// standalone command-route `LinearAnimation` [`PendingMotion`] (`arm: None`,
    /// `definition` pointing directly to `LinearAnimationBase`, with its
    /// authored block name written to `AnimationBase::namePropertyKey`).
    #[allow(clippy::too_many_arguments)]
    fn build_command_recording_motion(
        &mut self,
        board: &mut Board<'p>,
        keys: &Keys,
        component: ComponentId,
        styles: &BTreeMap<u32, u32>,
        name: &str,
        display_name: &str,
        motion: &Motion<'p>,
    ) -> Result<PendingMotion, Stop> {
        let mut targets: Vec<PendingMotionTarget> = Vec::new();
        let mut object_ids: HashMap<String, u32> = HashMap::new();
        let mut played: Vec<(u32, Vec<KeyedProperty>)> = Vec::new();
        for (place, track) in self.m().each(motion.tracks.iter().enumerate()) {
            let slot = self.command_target_slot(board, component, styles, track.object, &mut targets, &mut object_ids)?;
            let id = format!("{name}.{place}");
            let mut key_frames = Vec::new();
            let mut value_type = KeyedPropertyValueType::Number;
            for (nth, (at, value, curve)) in self.m().each(track.keys.iter().enumerate()) {
                let Some(key) = key_frame(format!("{id}.{nth}"), *at, value, curve.clone()) else {
                    return Err(self.fault("an animation that keys a property that is no number or color"));
                };
                value_type = key.value_type.clone();
                key_frames.push(key);
            }
            let mix_behavior = if matches!(value_type, KeyedPropertyValueType::Uint | KeyedPropertyValueType::Boolean) {
                KeyedPropertyMixBehavior::Discrete
            } else {
                KeyedPropertyMixBehavior::Interpolate
            };
            let keyed = KeyedProperty { id, property_key: track.key, value_type, mix_behavior, key_frames };
            self.meter.charge(played.len().saturating_add(1));
            match played.iter_mut().find(|(existing, _)| *existing == slot) { // unmetered: charged above
                Some((_, properties)) => properties.push(keyed),
                None => played.push((slot, vec![keyed])),
            }
        }
        if !motion.haptics.is_empty()
            && let Some(owner) = motion.haptic_owner
        {
            let slot = self.command_target_slot(board, component, styles, owner, &mut targets, &mut object_ids)?;
            let keyed = haptic_keyed_property(self.m(), name, &motion.haptics);
            self.meter.charge(played.len().saturating_add(1));
            match played.iter_mut().find(|(existing, _)| *existing == slot) { // unmetered: charged above
                Some((_, properties)) => properties.push(keyed),
                None => played.push((slot, vec![keyed])),
            }
        }
        let keyed_objects: Vec<KeyedObject> = played
            .into_iter() // unmetered: charged as each was keyed
            .map(|(slot, keyed_properties)| KeyedObject {
                id: format!("{name}.s{slot}"),
                object_key: format!("s{slot}"),
                keyed_properties,
            })
            .collect();
        let snapshot = AnimationGraphSnapshot {
            linear_animations: vec![LinearAnimation {
                id: name.to_owned(),
                name: Some(display_name.to_owned()),
                artboard_id: None,
                fps: motion.fps,
                duration: motion.duration,
                speed: motion.speed,
                loop_value: 0,
                enable_work_area: motion.work.map(|_| true),
                work_start: motion.work.map(|(start, _)| start),
                work_end: motion.work.map(|(_, end)| end),
                quantize: motion.quantize.then_some(true),
                keyed_objects,
            }],
            state_machines: Vec::new(),
        };
        let built = match build_animation_graph_runtime_objects(&snapshot, &object_ids) {
            Ok(built) => built,
            Err(error) => return Err(self.fault(&format!("a recording animation's records could not be built: {} at {}", error.code, error.path))),
        };
        self.meter.charge(built.objects.len().saturating_mul(3));
        let known: BTreeSet<&str> = built.objects.iter().map(|object| object.object_key.as_str()).collect(); // unmetered: charged above
        let orderable: Vec<OrderableRuntimeObject> = built
            .objects
            .iter() // unmetered: charged above
            .map(|object| OrderableRuntimeObject {
                object_key: object.object_key.clone(),
                stable_sort_key: object.stable_sort_key.clone(),
                record: RuntimeObjectRecord {
                    type_key: object.type_key,
                    properties: object.properties.clone(),
                },
                dependencies: object
                    .dependencies
                    .iter() // unmetered: charged above
                    .filter(|dependency| known.contains(dependency.target_key.as_str()))
                    .map(|dependency| ObjectDependency { target_key: dependency.target_key.clone(), reason: dependency.reason })
                    .collect(),
            })
            .collect(); // unmetered: charged above
        let ordered = match order_runtime_objects(&orderable) {
            Ok(ordered) => ordered,
            Err(error) => return Err(self.fault(&format!("a recording animation's records could not be ordered: {error}"))),
        };
        let parent_key = keys.get("ComponentBase::parentIdPropertyKey");
        let animation_key = keys.get("LinearAnimationBase");
        let interpolator_key = keys.get("InterpolatingKeyFrameBase::interpolatorIdPropertyKey");
        let spring_type = keys.get("SpringInterpolatorBase");
        let spring_bounce_key = keys.get("SpringInterpolatorBase::bouncePropertyKey");
        let mut spring_bounces: HashMap<&str, f32> = HashMap::new();
        for anim in &snapshot.linear_animations { // unmetered: single animation
            for ko in &anim.keyed_objects {
                for kp in &ko.keyed_properties {
                    for kf in &kp.key_frames {
                        if let Some(KeyFrameInterpolation::Spring { strength }) = kf.interpolation {
                            spring_bounces.insert(kf.id.as_str(), strength);
                        }
                    }
                }
            }
        }
        let mut interpolators: HashMap<String, usize> = HashMap::new();
        let mut animation: Option<u32> = None;
        for (pos, object) in self.m().each(ordered.iter().enumerate()) {
            if object.object_key.contains("/interpolator/") {
                interpolators.insert(object.object_key.clone(), pos);
            }
            if object.record.type_key == animation_key && animation.is_none() {
                animation = Some(u32::try_from(pos).unwrap_or(u32::MAX));
            }
        }
        let Some(definition) = animation else {
            return Err(self.fault("a command-route recording animation with no linear animation"));
        };
        let mut parts: Vec<PendingMotionPart> = Vec::with_capacity(ordered.len());
        for object in self.m().each(&ordered) {
            let named_interp = object.dependencies.iter().find_map(|dependency| interpolators.get(&dependency.target_key).copied()); // unmetered: a key's few dependencies
            let mut constants = Vec::with_capacity(object.record.properties.len());
            let mut wrote_interp = false;
            let bounce_override = (object.record.type_key == spring_type)
                .then(|| object.object_key.rsplit_once("/interpolator/").and_then(|(_, fid)| spring_bounces.get(fid).copied()))
                .flatten();
            for one in &object.record.properties { // unmetered: charged as ordered
                if one.key == parent_key {
                    continue;
                }
                if one.key == spring_bounce_key
                    && let Some(bounce) = bounce_override
                {
                    constants.push((one.key, element::Held::Value(V::Double(bounce))));
                } else if one.key == interpolator_key
                    && let Some(interp_pos) = named_interp
                {
                    constants.push((one.key, element::Held::Object(interp_pos)));
                    wrote_interp = true;
                } else {
                    constants.push((one.key, element::Held::Value(one.value.clone())));
                }
            }
            if !wrote_interp
                && let Some(interp_pos) = named_interp
            {
                constants.push((interpolator_key, element::Held::Object(interp_pos)));
            }
            parts.push(PendingMotionPart { kind: object.record.type_key, constants });
        }
        Ok(PendingMotion {
            component,
            arm: None,
            definition,
            targets,
            inputs: Vec::new(),
            triggers: Vec::new(),
            has_events: false,
            parts,
        })
    }

    /// Lower one command-route time-based animation (`animation=`, plus any
    /// `joins`, `animationend=`, and `animationcue=`) into a 1-layer
    /// `StateMachine` [`PendingMotion`].
    #[allow(clippy::too_many_arguments)]
    fn build_command_time_motion(
        &mut self,
        board: &mut Board<'p>,
        keys: &Keys,
        component: ComponentId,
        styles: &BTreeMap<u32, u32>,
        name: &str,
        motion: &Motion<'p>,
    ) -> Result<PendingMotion, Stop> {
        const MS: (f32, f32, bool) = (1000.0, 1.0, false);
        let timeline = |id: String, (fps, speed, quantize): (f32, f32, bool), duration: f32, loop_value: u8, work: Option<(f32, f32)>, keyed_objects: Vec<KeyedObject>| LinearAnimation {
            id: id.clone(),
            name: Some(id),
            artboard_id: None,
            fps,
            duration,
            speed,
            loop_value,
            enable_work_area: work.map(|_| true),
            work_start: work.map(|(start, _)| start),
            work_end: work.map(|(_, end)| end),
            quantize: quantize.then_some(true),
            keyed_objects,
        };
        let transition = |id: String, from: String, to: String, at_end: bool| StateTransition {
            id,
            from_state_id: from,
            to_state_id: to,
            conditions: Vec::new(),
            fire_actions: Vec::new(),
            mix: None,
            mix_time_mode: None,
            exit_time: at_end.then_some(1.0),
            exit_time_mode: at_end.then_some(ExitTimeMode::Normalized),
            random_weight: None,
            enable_exit_time: Some(at_end),
            enable_early_exit: None,
            pause_on_exit: None,
            hold: false,
        };

        let mut targets: Vec<PendingMotionTarget> = Vec::new();
        let mut object_ids: HashMap<String, u32> = HashMap::new();
        let mut played: Vec<(u32, Vec<KeyedProperty>)> = Vec::new();
        let mut wait_keys: Vec<(u32, Vec<KeyedProperty>)> = Vec::new();
        let mut rest: Vec<(u32, Vec<KeyedProperty>)> = Vec::new();
        let start_at = motion.work.map_or(0.0, |(start, _)| start);
        for (place, track) in self.m().each(motion.tracks.iter().enumerate()) {
            let slot = self.command_target_slot(board, component, styles, track.object, &mut targets, &mut object_ids)?;
            let id = format!("{name}.{place}");
            let mut key_frames = Vec::new();
            let mut value_type = KeyedPropertyValueType::Number;
            for (nth, (at, value, curve)) in self.m().each(track.keys.iter().enumerate()) {
                let Some(key) = key_frame(format!("{id}.{nth}"), *at, value, curve.clone()) else {
                    return Err(self.fault("an animation that keys a property that is no number or color"));
                };
                value_type = key.value_type.clone();
                key_frames.push(key);
            }
            let mix_behavior = if matches!(value_type, KeyedPropertyValueType::Uint | KeyedPropertyValueType::Boolean) {
                KeyedPropertyMixBehavior::Discrete
            } else {
                KeyedPropertyMixBehavior::Interpolate
            };
            let keyed = KeyedProperty { id: id.clone(), property_key: track.key, value_type, mix_behavior, key_frames };
            self.meter.charge(played.len().saturating_add(1));
            match played.iter_mut().find(|(existing, _)| *existing == slot) { // unmetered: charged above
                Some((_, properties)) => properties.push(keyed),
                None => played.push((slot, vec![keyed])),
            }
            if motion.delay > 0.0 {
                let wait_id = format!("{name}.wait.{place}");
                if let Some((_, opening, _)) = track.keys.iter().rev().find(|(at, _, _)| *at <= start_at + 1e-3).or_else(|| track.keys.first())
                    && let Some(key) = key_frame(format!("{wait_id}.0"), 0.0, opening, KeyFrameInterpolation::Hold)
                {
                    let keyed = KeyedProperty { id: wait_id, property_key: track.key, value_type: key.value_type.clone(), mix_behavior: KeyedPropertyMixBehavior::Discrete, key_frames: vec![key] };
                    match wait_keys.iter_mut().find(|(existing, _)| *existing == slot) { // unmetered: charged above
                        Some((_, properties)) => properties.push(keyed),
                        None => wait_keys.push((slot, vec![keyed])),
                    }
                }
            }
            let rest_id = format!("{name}.rest.{place}");
            if let Some(key) = track.own.as_ref().and_then(|own| key_frame(format!("{rest_id}.0"), 0.0, own, KeyFrameInterpolation::Hold)) {
                let keyed = KeyedProperty { id: rest_id, property_key: track.key, value_type: key.value_type.clone(), mix_behavior: KeyedPropertyMixBehavior::Discrete, key_frames: vec![key] };
                match rest.iter_mut().find(|(existing, _)| *existing == slot) { // unmetered: charged above
                    Some((_, properties)) => properties.push(keyed),
                    None => rest.push((slot, vec![keyed])),
                }
            }
        }
        if !motion.haptics.is_empty()
            && let Some(owner) = motion.haptic_owner
        {
            let slot = self.command_target_slot(board, component, styles, owner, &mut targets, &mut object_ids)?;
            let keyed = haptic_keyed_property(self.m(), name, &motion.haptics);
            self.meter.charge(played.len().saturating_add(1));
            match played.iter_mut().find(|(existing, _)| *existing == slot) { // unmetered: charged above
                Some((_, properties)) => properties.push(keyed),
                None => played.push((slot, vec![keyed])),
            }
        }
        let objects = |of: &str, keyed: Vec<(u32, Vec<KeyedProperty>)>| -> Vec<KeyedObject> {
            keyed
                .into_iter() // unmetered: charged as each was keyed
                .map(|(slot, keyed_properties)| KeyedObject { id: format!("{of}.s{slot}"), object_key: format!("s{slot}"), keyed_properties })
                .collect()
        };
        let mut events: Vec<String> = Vec::new();
        let mut keyed_objects = objects(name, played);
        if let Some(cue) = &motion.cue {
            let ev_pos = u32::try_from(events.len()).unwrap_or(u32::MAX);
            events.push(cue.event.clone());
            let cue_slot = u32::try_from(targets.len()).unwrap_or(u32::MAX);
            targets.push(PendingMotionTarget::Part(ev_pos));
            object_ids.insert(format!("s{cue_slot}"), cue_slot);
            let id = format!("{name}.cue");
            let key = KeyFrame { id: format!("{id}.0"), frame: cue.at, value_type: KeyedPropertyValueType::Callback, value: ().into(), interpolation: None };
            let keyed = KeyedProperty {
                id: id.clone(),
                property_key: keys.get("EventBase::triggerPropertyKey"),
                value_type: KeyedPropertyValueType::Callback,
                mix_behavior: KeyedPropertyMixBehavior::Discrete,
                key_frames: vec![key],
            };
            keyed_objects.push(KeyedObject { id: format!("{id}.s{cue_slot}"), object_key: format!("s{cue_slot}"), keyed_properties: vec![keyed] });
        }
        let loop_value = match (motion.infinite, motion.alternate) {
            (false, _) => 0,
            (true, false) => 1,
            (true, true) => 2,
        };
        let mut timelines = vec![timeline(name.to_owned(), (motion.fps, motion.speed, motion.quantize), motion.duration, loop_value, motion.work, keyed_objects)];
        let state = |state: &str| format!("{name}.{state}");
        let animated = |id: String, animation: String| LayerState::Animation { id, animation_id: Some(animation), speed: None, random: None, reset: None, fire_actions: Vec::new() };
        let mut states = vec![
            LayerState::Entry { id: state("entry"), random: None, reset: None, fire_actions: Vec::new() },
            LayerState::Any { id: state("any"), random: None, reset: None, fire_actions: Vec::new() },
            LayerState::Exit { id: state("exit"), random: None, reset: None, fire_actions: Vec::new() },
        ];
        let mut transitions = Vec::new();
        if motion.delay > 0.0 {
            let wait = state("wait");
            timelines.push(timeline(wait.clone(), MS, motion.delay, 0, None, objects(&wait, wait_keys)));
            states.push(animated(state("waiting"), wait));
            transitions.push(transition(state("waits"), state("entry"), state("waiting"), false));
            transitions.push(transition(state("starts"), state("waiting"), state("playing"), true));
        } else {
            transitions.push(transition(state("starts"), state("entry"), state("playing"), false));
        }
        states.push(animated(state("playing"), name.to_owned()));
        if !motion.infinite {
            let restoring = state("rest");
            timelines.push(timeline(restoring.clone(), MS, 1.0, 0, None, objects(&restoring, rest)));
            states.push(animated(state("restoring"), restoring));
            let fire_actions = match &motion.ends {
                Some((event_name, _)) => {
                    let ev_pos = u32::try_from(events.len()).unwrap_or(u32::MAX);
                    events.push(event_name.clone());
                    let key = format!("ev{ev_pos}");
                    object_ids.insert(key.clone(), ev_pos);
                    vec![StateFireAction::FireEvent { id: state("ended.fire"), event_object_key: key, occurs: Some(StateFireOccurs::AtStart) }]
                }
                None => Vec::new(),
            };
            states.push(LayerState::Animation { id: state("done"), animation_id: Some(STILL.to_owned()), speed: None, random: None, reset: None, fire_actions });
            transitions.push(transition(state("ends"), state("playing"), state("restoring"), true));
            transitions.push(transition(state("restored"), state("restoring"), state("done"), true));
            timelines.push(timeline(STILL.to_owned(), MS, 0.0, 0, None, Vec::new()));
        }
        self.meter.charge(states.len().saturating_add(transitions.len()));
        let state_machine = StateMachine {
            id: format!("{name}.machine"),
            name: motion.authored_block.clone(),
            artboard_id: None,
            inputs: Vec::new(),
            layers: vec![StateMachineLayer { id: format!("{name}.layer"), name: Some(name.to_owned()), states, transitions }],
        };
        self.build_command_graph(keys, component, motion.made_arm, &events, targets, timelines, state_machine, &object_ids, &[])
    }

    /// Lower a component's `animator` block into a command-route
    /// [`PendingMotion`] (`arm: None`).
    #[allow(clippy::too_many_arguments)]
    fn build_command_animator(
        &mut self,
        board: &mut Board<'p>,
        keys: &Keys,
        component: ComponentId,
        component_file: &str,
        component_name: &str,
        animator: &'p AnimatorDecl,
        mut stated: Vec<Motion<'p>>,
        styles: &BTreeMap<u32, u32>,
    ) -> Result<PendingMotion, Stop> {
        let program = self.program;
        let moves = animator.moves();
        let mut inputs = Vec::new();
        let mut waits: Vec<Option<String>> = Vec::with_capacity(moves.len());
        for (place, (_, _, one)) in self.m().each(moves.iter().enumerate()) {
            let wait = one.when.as_ref().map(|_| move_input(place));
            if let Some(input) = &wait {
                self.meter.charge(input.len());
                inputs.push(StateMachineInput::Number { id: input.clone(), name: input.clone(), default_value: None });
            }
            waits.push(wait);
        }
        // Triggers: each declared trigger becomes a `StateMachineInput::Trigger`.
        let mut trigger_ids: Vec<String> = Vec::with_capacity(animator.triggers.len());
        for trig in self.m().each(&animator.triggers) {
            let id = trig.text.clone();
            self.meter.charge(id.len());
            inputs.push(StateMachineInput::Trigger { id: id.clone(), name: id.clone() });
            trigger_ids.push(id);
        }
        // Blend, mix, and layer-mix number inputs.
        let mut layer_mix_input_indices: Vec<Option<u32>> = Vec::with_capacity(animator.layers.len());
        for (at, layer) in self.m().each(animator.layers.iter().enumerate()) {
            let mix_idx = if matches!(layer.mix, Some(crate::checked::LayerMix::Expr(_))) {
                let idx = u32::try_from(inputs.len()).unwrap_or(u32::MAX);
                let name = layer_mix_input(at);
                self.meter.charge(name.len());
                inputs.push(StateMachineInput::Number { id: name.clone(), name, default_value: Some(1.0) });
                Some(idx)
            } else {
                None
            };
            layer_mix_input_indices.push(mix_idx);
            for (place, state) in self.m().each(layer.states.iter().enumerate()) {
                match &state.kind {
                    crate::checked::AnimatorStateKind::Animation { .. } | crate::checked::AnimatorStateKind::Empty { .. } => {}
                    crate::checked::AnimatorStateKind::Blend1D { .. } => {
                        let name = blend_input(at, place);
                        self.meter.charge(name.len());
                        inputs.push(StateMachineInput::Number { id: name.clone(), name, default_value: Some(0.0) });
                    }
                    crate::checked::AnimatorStateKind::BlendDirect { entries } => {
                        for (e_idx, entry) in self.m().each(entries.iter().enumerate()) {
                            if matches!(entry.weight, crate::checked::MixWeight::Expr(_)) {
                                let name = mix_input(at, place, e_idx);
                                self.meter.charge(name.len());
                                inputs.push(StateMachineInput::Number { id: name.clone(), name, default_value: Some(0.0) });
                            }
                        }
                    }
                }
            }
        }
        let mut targets: Vec<PendingMotionTarget> = Vec::new();
        let mut object_ids: HashMap<String, u32> = HashMap::new();
        let mut events: Vec<String> = Vec::new();
        let mut timelines = Vec::new();
        let mut layers = Vec::new();
        let mut layer_extra: Vec<Vec<(u16, V)>> = Vec::with_capacity(animator.layers.len());
        for (at, layer) in self.m().each(animator.layers.iter().enumerate()) {
            let mut extra = Vec::new();
            if layer.additive {
                extra.push((PROP_SM_LAYER_BLEND_MODE, V::Uint(1)));
            }
            match &layer.mix {
                Some(crate::checked::LayerMix::Literal(v)) => {
                    extra.push((PROP_SM_LAYER_MIX_VALUE, V::Double(*v as f32)));
                }
                Some(crate::checked::LayerMix::Expr(_)) => {
                    if let Some(idx) = layer_mix_input_indices.get(at).copied().flatten() {
                        extra.push((PROP_SM_LAYER_MIX_INPUT_ID, V::Uint(idx)));
                    }
                }
                None => {}
            }
            layer_extra.push(extra);

            let mut speeds = Vec::with_capacity(layer.states.len());
            let name = format!("animator.{at}");
            let named = |one: &str| format!("{name}.{one}");
            let played_id = |place: usize| format!("{name}.s{place}");
            let mut states = vec![
                LayerState::Entry { id: named("entry"), random: layer.entry_random, reset: layer.entry_reset, fire_actions: Vec::new() },
                LayerState::Any { id: named("any"), random: layer.any_random, reset: layer.any_reset, fire_actions: Vec::new() },
                LayerState::Exit { id: named("exit"), random: None, reset: None, fire_actions: Vec::new() },
            ];
            for (place, one) in self.m().each(layer.states.iter().enumerate()) {
                let id = played_id(place);
                let fire_actions = if one.entered.is_some() {
                    let ev_pos = u32::try_from(events.len()).unwrap_or(u32::MAX);
                    let ev_name = state_event(at, place);
                    self.meter.charge(ev_name.len());
                    events.push(ev_name);
                    let key = format!("ev{ev_pos}");
                    object_ids.insert(key.clone(), ev_pos);
                    vec![StateFireAction::FireEvent { id: format!("{id}.fire"), event_object_key: key, occurs: Some(StateFireOccurs::AtStart) }]
                } else {
                    Vec::new()
                };
                match &one.kind {
                    crate::checked::AnimatorStateKind::Animation { animation, speed } => {
                        let Some(block) = program.keyframes.get(animation.keyframes) else {
                            return Err(self.fault("a state's animation of no `keyframes` block"));
                        };
                        let frames = animation.frames(block);
                        speeds.push(frames.speed * speed.unwrap_or(1.0));
                        let mut tracks = Vec::new();
                        let mut rest = Vec::new();
                        for motion in self.m().each(core::mem::take(&mut stated)) {
                            if motion.clock == animation.clock {
                                tracks.extend(motion.tracks);
                            } else {
                                rest.push(motion);
                            }
                        }
                        stated = rest;
                        let tl = self.build_command_timeline(board, component, styles, &id, animation, block, &frames, &tracks, &mut targets, &mut object_ids)?;
                        timelines.push(tl);
                        states.push(LayerState::Animation {
                            id: format!("{id}.state"),
                            animation_id: Some(id),
                            speed: *speed,
                            random: one.random,
                            reset: one.reset,
                            fire_actions,
                        });
                    }
                    // A state that plays nothing plays a timeline that keys
                    // nothing: each element holds as it is, and the engine
                    // goes on through a move from it that already holds
                    // ([`still_timeline`]).
                    // At unit speed whatever `speed=` says: it is kept in
                    // the source for a block the state is given later, and
                    // the timeline must run out for the engine to go on.
                    crate::checked::AnimatorStateKind::Empty { .. } => {
                        speeds.push(1.0);
                        timelines.push(still_timeline(&id));
                        states.push(LayerState::Animation {
                            id: format!("{id}.state"),
                            animation_id: Some(id),
                            speed: None,
                            random: one.random,
                            reset: one.reset,
                            fire_actions,
                        });
                    }
                    crate::checked::AnimatorStateKind::Blend1D { entries, .. } => {
                        speeds.push(1.0);
                        let mut blend_anims = Vec::with_capacity(entries.len());
                        for (e_idx, entry) in self.m().each(entries.iter().enumerate()) {
                            let Some(block) = program.keyframes.get(entry.animation.keyframes) else {
                                return Err(self.fault("a blend entry's animation of no `keyframes` block"));
                            };
                            let frames = entry.animation.frames(block);
                            let mut tracks = Vec::new();
                            let mut rest = Vec::new();
                            for motion in self.m().each(core::mem::take(&mut stated)) {
                                if motion.clock == entry.animation.clock {
                                    tracks.extend(motion.tracks);
                                } else {
                                    rest.push(motion);
                                }
                            }
                            stated = rest;
                            let anim_id = format!("{id}.b{e_idx}");
                            let tl = self.build_command_timeline(board, component, styles, &anim_id, &entry.animation, block, &frames, &tracks, &mut targets, &mut object_ids)?;
                            timelines.push(tl);
                            blend_anims.push(BlendAnimation1D {
                                id: format!("{anim_id}.ba"),
                                animation_id: anim_id,
                                value: entry.position,
                            });
                        }
                        states.push(LayerState::Blend1D {
                            id: format!("{id}.state"),
                            value: BlendValueSource::StateMachineInput { input_id: blend_input(at, place) },
                            animations: blend_anims,
                            random: one.random,
                            reset: one.reset,
                            fire_actions,
                        });
                    }
                    crate::checked::AnimatorStateKind::BlendDirect { entries } => {
                        speeds.push(1.0);
                        let mut blend_anims = Vec::with_capacity(entries.len());
                        for (e_idx, entry) in self.m().each(entries.iter().enumerate()) {
                            let Some(block) = program.keyframes.get(entry.animation.keyframes) else {
                                return Err(self.fault("a mix entry's animation of no `keyframes` block"));
                            };
                            let frames = entry.animation.frames(block);
                            let mut tracks = Vec::new();
                            let mut rest = Vec::new();
                            for motion in self.m().each(core::mem::take(&mut stated)) {
                                if motion.clock == entry.animation.clock {
                                    tracks.extend(motion.tracks);
                                } else {
                                    rest.push(motion);
                                }
                            }
                            stated = rest;
                            let anim_id = format!("{id}.x{e_idx}");
                            let tl = self.build_command_timeline(board, component, styles, &anim_id, &entry.animation, block, &frames, &tracks, &mut targets, &mut object_ids)?;
                            timelines.push(tl);
                            let mix = match &entry.weight {
                                crate::checked::MixWeight::Literal(v) => BlendValueSource::Literal { value: *v * 100.0 },
                                crate::checked::MixWeight::Expr(_) => BlendValueSource::StateMachineInput { input_id: mix_input(at, place, e_idx) },
                            };
                            blend_anims.push(BlendAnimationDirect {
                                id: format!("{anim_id}.bd"),
                                animation_id: anim_id,
                                mix,
                            });
                        }
                        states.push(LayerState::BlendDirect {
                            id: format!("{id}.state"),
                            animations: blend_anims,
                            random: one.random,
                            reset: one.reset,
                            fire_actions,
                        });
                    }
                }
            }
            let mut transitions = Vec::new();
            for (place, ((_, from, one), wait)) in self.m().each(moves.iter().zip(&waits).enumerate()).filter(|(_, ((of, _, _), _))| *of == at) {
                let speed = match from {
                    MoveFrom::State(state) => speeds.get(*state).copied().unwrap_or(1.0),
                    MoveFrom::Entry | MoveFrom::Any => 1.0,
                };
                let from = match from {
                    MoveFrom::Entry => named("entry"),
                    MoveFrom::Any => named("any"),
                    MoveFrom::State(state) => format!("{}.state", played_id(*state)),
                };
                let (exit_time, exit_time_mode) = match one.exit_time.map(|mark| exit_in_play(mark, speed)) {
                    Some((value, mode)) => (Some(value), Some(mode)),
                    None => (None, None),
                };
                let mut conditions = Vec::new();
                if let Some(input) = wait {
                    conditions.push(StateTransitionCondition::Input { input_id: input.clone(), comparator: TransitionComparator::Eq, value: Some(1.0_f32.into()) });
                }
                if let Some(trig_idx) = one.on
                    && let Some(trig_id) = trigger_ids.get(trig_idx)
                {
                    conditions.push(StateTransitionCondition::Input { input_id: trig_id.clone(), comparator: TransitionComparator::Fired, value: None });
                }
                transitions.push(StateTransition {
                    id: named(&format!("m{place}")),
                    from_state_id: from,
                    to_state_id: format!("{}.state", played_id(one.to)),
                    conditions,
                    fire_actions: Vec::new(),
                    mix: Some(one.duration as f32),
                    mix_time_mode: None,
                    exit_time,
                    exit_time_mode,
                    random_weight: one.weight.map(|w| w as f32),
                    enable_exit_time: Some(exit_time.is_some()),
                    enable_early_exit: None,
                    pause_on_exit: None,
                    hold: false,
                });
            }
            self.meter.charge(states.len().saturating_add(transitions.len()));
            layers.push(StateMachineLayer { id: named("layer"), name: Some(layer.name.text.clone()), states, transitions });
        }
        if !stated.is_empty() {
            return Err(self.fault("an element a state's block names with no state that plays it"));
        }
        let machine_name = if component_file.is_empty() {
            format!("{component_name}::animator")
        } else {
            format!("{component_file}::{component_name}::animator")
        };
        let state_machine = StateMachine {
            id: "animator.machine".to_owned(),
            name: Some(machine_name),
            artboard_id: None,
            inputs,
            layers,
        };
        self.build_command_graph(keys, component, None, &events, targets, timelines, state_machine, &object_ids, &layer_extra)
    }

    #[allow(clippy::too_many_arguments)]
    fn build_command_timeline(
        &mut self,
        board: &mut Board<'p>,
        component: ComponentId,
        styles: &BTreeMap<u32, u32>,
        id: &str,
        animation: &'p Animation,
        block: &'p KeyframesDecl,
        frames: &crate::checked::Frames,
        tracks: &[Track<'p>],
        targets: &mut Vec<PendingMotionTarget>,
        object_ids: &mut HashMap<String, u32>,
    ) -> Result<LinearAnimation, Stop> {
        let mut keyed_by_slot: Vec<(u32, Vec<KeyedProperty>)> = Vec::new();
        for (track_idx, track) in self.m().each(tracks.iter().enumerate()) {
            let slot = self.command_target_slot(board, component, styles, track.object, targets, object_ids)?;
            let prop_id = format!("{id}.{track_idx}");
            let mut key_frames = Vec::new();
            let mut value_type = KeyedPropertyValueType::Number;
            for (nth, (frame, value, curve)) in self.m().each(track.keys.iter().enumerate()) {
                let Some(key) = key_frame(format!("{prop_id}.{nth}"), *frame, value, curve.clone()) else {
                    return Err(self.fault("an animation that keys a property that is no number or color"));
                };
                value_type = key.value_type.clone();
                key_frames.push(key);
            }
            let mix_behavior = if matches!(value_type, KeyedPropertyValueType::Uint | KeyedPropertyValueType::Boolean) {
                KeyedPropertyMixBehavior::Discrete
            } else {
                KeyedPropertyMixBehavior::Interpolate
            };
            let keyed = KeyedProperty { id: prop_id, property_key: track.key, value_type, mix_behavior, key_frames };
            self.meter.charge(keyed_by_slot.len().saturating_add(1));
            match keyed_by_slot.iter_mut().find(|(existing, _)| *existing == slot) { // unmetered: charged above
                Some((_, properties)) => properties.push(keyed),
                None => keyed_by_slot.push((slot, vec![keyed])),
            }
        }
        let beats = haptic_beats(self.m(), animation, block);
        if !beats.is_empty() {
            // Component root owner gates animator state haptics by component mount & visibility.
            // Placed components (`board.is_made`) forbid `MotionTarget::File` in `primer-plan`,
            // so prefer a top-level made element, then any track target, then the first made
            // element, and only fall back to `Aimed::Record(0)` on file-backed artboards.
            let owner = board
                .made
                .iter() // unmetered: component top-level element lookup
                .position(|m| matches!(m.at, super::MadeAt::Top { holder, .. } if holder == primer_plan::ObjectId(0)))
                .or_else(|| board.made.iter().position(|m| matches!(m.at, super::MadeAt::Top { .. }))) // unmetered: component top-level element lookup
                .map(|made| Aimed::Made { made, position: 0 })
                .or_else(|| {
                    tracks.iter().find_map(|t| match t.object { // unmetered: bounded by tracks
                        Aimed::Made { made, .. } => Some(Aimed::Made { made, position: 0 }),
                        _ => None,
                    })
                })
                .or_else(|| (!board.made.is_empty()).then_some(Aimed::Made { made: 0, position: 0 }))
                .or_else(|| (!board.is_made).then_some(Aimed::Record(0)));
            if let Some(owner) = owner {
                let slot = self.command_target_slot(board, component, styles, owner, targets, object_ids)?;
                let keyed = haptic_keyed_property(self.m(), id, &beats);
                self.meter.charge(keyed_by_slot.len().saturating_add(1));
                match keyed_by_slot.iter_mut().find(|(existing, _)| *existing == slot) { // unmetered: charged above
                    Some((_, properties)) => properties.push(keyed),
                    None => keyed_by_slot.push((slot, vec![keyed])),
                }
            }
        }
        let keyed_objects: Vec<KeyedObject> = keyed_by_slot
            .into_iter() // unmetered: charged as each was keyed
            .map(|(slot, keyed_properties)| KeyedObject { id: format!("{id}.s{slot}"), object_key: format!("s{slot}"), keyed_properties })
            .collect();
        let loop_value = match (animation.infinite, animation.alternate) {
            (false, _) => 0,
            (true, false) => 1,
            (true, true) => 2,
        };
        Ok(LinearAnimation {
            id: id.to_owned(),
            name: Some(id.to_owned()),
            artboard_id: None,
            fps: frames.fps,
            duration: frames.duration,
            speed: frames.speed,
            loop_value,
            enable_work_area: frames.work.map(|_| true),
            work_start: frames.work.map(|(start, _)| start),
            work_end: frames.work.map(|(_, end)| end),
            quantize: block.quantize.then_some(true),
            keyed_objects,
        })
    }

    /// The timelines and layers of the artboard's animations, once every
    /// record it holds and the timelines of its fade and steps are written;
    /// `styles` is each box's layout style. Its `animator`'s layers follow
    /// its elements' ([`Self::animator_layers`]). When `recording_root` is
    /// present, that motion emits one standalone `LinearAnimation` named for
    /// its `keyframes` block (carrying both ordinary elements' tracks and
    /// recording tag nodes' custom property tracks) with no state machine
    /// layer or `.rest` timeline.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn motions(
        &mut self,
        board: &mut Board<'p>,
        keys: &Keys,
        component: ComponentId,
        component_file: &str,
        component_name: &str,
        styles: &BTreeMap<u32, u32>,
        animator: Option<&'p AnimatorDecl>,
        recording_root: Option<&'p Animation>,
        command_clocks: &HashSet<usize>,
    ) -> Gen {
        if board.motions.is_empty() && animator.is_none() {
            return Ok(());
        }
        // Each motion an element joins, its tracks added to the motion of
        // the element that plays the block, so they share its one
        // timeline: one start, one length, one curve and one end. Those of
        // an `animator`'s states are its states' ([`Self::animator_layers`]).
        let mut motions: Vec<Motion<'p>> = Vec::new();
        let mut joined: Vec<Motion<'p>> = Vec::new();
        let mut stated: Vec<Motion<'p>> = Vec::new();
        for motion in self.m().each(core::mem::take(&mut board.motions)) {
            if motion.state.is_some() {
                stated.push(motion);
            } else if motion.joined {
                joined.push(motion);
            } else {
                motions.push(motion);
            }
        }
        for motion in self.m().each(joined) {
            let Some(player) = self.m().each(motions.iter_mut()).find(|player| player.clock == motion.clock) else {
                // The player's own frames were refused, and the build
                // stops there: its joined motions go with it.
                if self.stopped() {
                    continue;
                }
                return Err(self.fault("an element a heading names with no element that plays the block"));
            };
            player.tracks.extend(motion.tracks);
        }
        let mut object_ids: HashMap<String, u32> = HashMap::new();
        let (mut timelines, mut layers) = (Vec::new(), Vec::new());
        let mut followed: Vec<(String, u32)> = Vec::new();
        let mut once = false;
        // The key a state's fire names an event by.
        let fired = |local_id: u32| format!("e{local_id}");
        // A timeline's frame rate, its speed and whether it quantizes.
        const MS: (f32, f32, bool) = (1000.0, 1.0, false);
        let timeline = |id: String, name: String, (fps, speed, quantize): (f32, f32, bool), duration: f32, loop_value: u8, work: Option<(f32, f32)>, keyed_objects: Vec<KeyedObject>| LinearAnimation {
            id,
            name: Some(name),
            artboard_id: None,
            fps,
            duration,
            speed,
            loop_value,
            enable_work_area: work.map(|_| true),
            work_start: work.map(|(start, _)| start),
            work_end: work.map(|(_, end)| end),
            quantize: quantize.then_some(true),
            keyed_objects,
        };
        let transition = |id: String, from: String, to: String, at_end: bool| StateTransition {
            id,
            from_state_id: from,
            to_state_id: to,
            conditions: Vec::new(),
            fire_actions: Vec::new(),
            mix: None,
            mix_time_mode: None,
            exit_time: at_end.then_some(1.0),
            exit_time_mode: at_end.then_some(ExitTimeMode::Normalized),
            random_weight: None,
            enable_exit_time: Some(at_end),
            enable_early_exit: None,
            pause_on_exit: None,
            hold: false,
        };
        let mut recording_root_timeline: Option<u32> = None;
        for (at, motion) in self.m().each(motions.iter().enumerate()) {
            let recording_block = recording_root.and_then(|root_anim| {
                (motion.clock == root_anim.clock)
                    .then(|| self.program.keyframes.get(root_anim.keyframes).map(|block| (root_anim, block)))
                    .flatten()
            });
            // Keep graph IDs strictly internal (`motion{at}`) so a recording
            // root keyframes name like `motion1` or `machine` never collides
            // with another motion or the state machine's graph ID.
            let name = format!("motion{at}");
            let display_name = match recording_block {
                Some((_, block)) => block.name.text.clone(),
                None => name.clone(),
            };
            if let Some(follow) = &motion.follow
                && follow.record.is_none()
            {
                let source = if matches!(follow.axis, FollowAxis::Presentation | FollowAxis::PresentationCover) {
                    PendingFollowRef::Presentation
                } else if let Some(&(made, position)) = board.made_follow_sources.get(&follow.source) {
                    PendingFollowRef::Made { made, position }
                } else if let Some(&local_id) = board.follow_sources.get(&follow.source) {
                    PendingFollowRef::File(self.file_object_for(board, component, local_id))
                } else if self.stopped() {
                    continue;
                } else {
                    return Err(self.fault("a scroll-followed animation with no follow record"));
                };
                // `PlayFollow` requires every target slot to exist at start, so
                // split joined tracks across distinct created arms into
                // per-arm `PendingFollow`s sharing the same source and range.
                let mut by_arm: Vec<(Option<ArmId>, Vec<(PendingFollowRef, u16, &[(f32, V, KeyFrameInterpolation)])>)> = Vec::new();
                for track in self.m().each(&motion.tracks) {
                    let (target, track_arm) = match track.object {
                        Aimed::Made { made, position } => {
                            let track_arm = board.made.get(made).and_then(|one| self.made_arm(board, one.at));
                            (PendingFollowRef::Made { made, position }, track_arm)
                        }
                        Aimed::Record(local_id) => (PendingFollowRef::File(self.file_object_for(board, component, local_id)), None),
                        Aimed::StyleOf(at) => {
                            let Some(&local_id) = styles.get(&at) else {
                                return Err(self.fault("an animation that keys the layout style of no box"));
                            };
                            (PendingFollowRef::File(self.file_object_for(board, component, local_id)), None)
                        }
                    };
                    self.meter.charge(by_arm.len().saturating_add(1));
                    match by_arm.iter_mut().find(|(existing, _)| *existing == track_arm) { // unmetered: charged above
                        Some((_, group)) => group.push((target, track.key, &track.keys)),
                        None => by_arm.push((track_arm, vec![(target, track.key, &track.keys)])),
                    }
                }
                let resolved_haptic: Option<(Option<ArmId>, PendingFollowRef)> = if !motion.haptics.is_empty()
                    && let Some(owner) = motion.haptic_owner
                {
                    let (owner_ref, owner_arm) = match owner {
                        Aimed::Made { made, position } => {
                            let owner_arm = board.made.get(made).and_then(|one| self.made_arm(board, one.at));
                            (PendingFollowRef::Made { made, position }, owner_arm)
                        }
                        Aimed::Record(local_id) => (PendingFollowRef::File(self.file_object_for(board, component, local_id)), None),
                        Aimed::StyleOf(at) => {
                            let Some(&local_id) = styles.get(&at) else {
                                return Err(self.fault("an animation that keys the layout style of no box"));
                            };
                            (PendingFollowRef::File(self.file_object_for(board, component, local_id)), None)
                        }
                    };
                    Some((owner_arm, owner_ref))
                } else {
                    None
                };
                if let Some((owner_arm, _)) = resolved_haptic {
                    self.meter.charge(by_arm.len().saturating_add(1));
                    if !by_arm.iter().any(|(existing, _)| *existing == owner_arm) { // unmetered: charged above
                        by_arm.push((owner_arm, Vec::new()));
                    }
                }
                if by_arm.is_empty() {
                    by_arm.push((motion.made_arm, Vec::new()));
                }
                for (nth, (arm, resolved_tracks)) in self.m().each(by_arm.into_iter().enumerate()) {
                    let follow_name = if nth == 0 { name.clone() } else { format!("{name}.a{nth}") };
                    let haptic = resolved_haptic.and_then(|(owner_arm, owner_ref)| {
                        (owner_arm == arm).then_some((owner_ref, motion.haptics.as_slice()))
                    });
                    let pending = self.build_command_follow(
                        keys,
                        component,
                        arm,
                        &follow_name,
                        (motion.fps, motion.speed, motion.quantize),
                        motion.duration,
                        motion.work,
                        follow,
                        source,
                        &resolved_tracks,
                        haptic,
                    )?;
                    board.made_follows.push(pending);
                }
                continue;
            }
            if let Some((_, block)) = recording_block
                && (board.is_made || motion.made_player || motion.uses_made())
            {
                let pending = self.build_command_recording_motion(board, keys, component, styles, &name, &block.name.text, motion)?;
                board.made_motions.push(pending);
                continue;
            }
            if recording_block.is_none() && motion.follow.is_none() && command_clocks.contains(&motion.clock) {
                let pending = self.build_command_time_motion(board, keys, component, styles, &name, motion)?;
                board.made_motions.push(pending);
                continue;
            }
            // Each record it keys, in the order first keyed, and its keyed
            // properties: as it plays, as it waits during a delay, and as it is put back.
            let mut played: Vec<(u32, Vec<KeyedProperty>)> = Vec::new();
            let mut wait_keys: Vec<(u32, Vec<KeyedProperty>)> = Vec::new();
            let mut rest: Vec<(u32, Vec<KeyedProperty>)> = Vec::new();
            let start_at = motion.work.map_or(0.0, |(start, _)| start);
            for (place, track) in self.m().each(motion.tracks.iter().enumerate()) {
                let local_id = match track.object {
                    Aimed::Record(local_id) => Some(local_id),
                    Aimed::StyleOf(at) => styles.get(&at).copied(),
                    Aimed::Made { .. } => None,
                };
                let Some(local_id) = local_id else {
                    return Err(self.fault("an animation that keys the layout style of no box"));
                };
                object_ids.insert(format!("o{local_id}"), local_id);
                let id = format!("{name}.{place}");
                let mut key_frames = Vec::new();
                let mut value_type = KeyedPropertyValueType::Number;
                for (nth, (at, value, curve)) in self.m().each(track.keys.iter().enumerate()) {
                    let Some(key) = key_frame(format!("{id}.{nth}"), *at, value, curve.clone()) else {
                        return Err(self.fault("an animation that keys a property that is no number or color"));
                    };
                    value_type = key.value_type.clone();
                    key_frames.push(key);
                }
                // A word or boolean is held, never mixed.
                let mix_behavior = if matches!(value_type, KeyedPropertyValueType::Uint | KeyedPropertyValueType::Boolean) {
                    KeyedPropertyMixBehavior::Discrete
                } else {
                    KeyedPropertyMixBehavior::Interpolate
                };
                let keyed = KeyedProperty { id: id.clone(), property_key: track.key, value_type, mix_behavior, key_frames };
                self.meter.charge(played.len().saturating_add(1));
                match played.iter_mut().find(|(object, _)| *object == local_id) { // unmetered: charged above
                    Some((_, properties)) => properties.push(keyed),
                    None => played.push((local_id, vec![keyed])),
                }
                if recording_block.is_none() {
                    if motion.delay > 0.0 {
                        let wait_id = format!("{name}.wait.{place}");
                        if let Some((_, opening, _)) = track.keys.iter().rev().find(|(at, _, _)| *at <= start_at + 1e-3).or_else(|| track.keys.first())
                            && let Some(key) = key_frame(format!("{wait_id}.0"), 0.0, opening, KeyFrameInterpolation::Hold)
                        {
                            let keyed = KeyedProperty { id: wait_id, property_key: track.key, value_type: key.value_type.clone(), mix_behavior: KeyedPropertyMixBehavior::Discrete, key_frames: vec![key] };
                            match wait_keys.iter_mut().find(|(object, _)| *object == local_id) { // unmetered: charged above
                                Some((_, properties)) => properties.push(keyed),
                                None => wait_keys.push((local_id, vec![keyed])),
                            }
                        }
                    }
                    let id = format!("{name}.rest.{place}");
                    if let Some(key) = track.own.as_ref().and_then(|own| key_frame(format!("{id}.0"), 0.0, own, KeyFrameInterpolation::Hold)) {
                        let keyed = KeyedProperty { id, property_key: track.key, value_type: key.value_type.clone(), mix_behavior: KeyedPropertyMixBehavior::Discrete, key_frames: vec![key] };
                        match rest.iter_mut().find(|(object, _)| *object == local_id) { // unmetered: charged above
                            Some((_, properties)) => properties.push(keyed),
                            None => rest.push((local_id, vec![keyed])),
                        }
                    }
                }
            }
            if !motion.haptics.is_empty()
                && let Some(owner) = motion.haptic_owner
            {
                let local_id = match owner {
                    Aimed::Record(local_id) => Some(local_id),
                    Aimed::StyleOf(at) => styles.get(&at).copied(),
                    Aimed::Made { .. } => None,
                };
                if let Some(local_id) = local_id {
                    object_ids.insert(format!("o{local_id}"), local_id);
                    let keyed = haptic_keyed_property(self.m(), &name, &motion.haptics);
                    self.meter.charge(played.len().saturating_add(1));
                    match played.iter_mut().find(|(object, _)| *object == local_id) { // unmetered: charged above
                        Some((_, properties)) => properties.push(keyed),
                        None => played.push((local_id, vec![keyed])),
                    }
                }
            }
            let objects = |of: &str, keyed: Vec<(u32, Vec<KeyedProperty>)>| -> Vec<KeyedObject> {
                keyed
                    .into_iter() // unmetered: charged as each was keyed
                    .map(|(local_id, keyed_properties)| KeyedObject { id: format!("{of}.o{local_id}"), object_key: format!("o{local_id}"), keyed_properties })
                    .collect()
            };
            let loop_value = if motion.follow.is_some() || recording_block.is_some() {
                0
            } else {
                match (motion.infinite, motion.alternate) {
                    (false, _) => 0,
                    (true, false) => 1,
                    (true, true) => 2,
                }
            };
            let mut keyed_objects = objects(&name, played);
            // Its cue: a callback key of its event's trigger at the cue's
            // frame, which fires the event each time a play passes it.
            match &motion.cue {
                Some(Cued { at, fired: Some(local_id), .. }) => {
                    object_ids.insert(fired(*local_id), *local_id);
                    let id = format!("{name}.cue");
                    let key = KeyFrame { id: format!("{id}.0"), frame: *at, value_type: KeyedPropertyValueType::Callback, value: ().into(), interpolation: None };
                    let keyed = KeyedProperty { id: id.clone(), property_key: keys.get("EventBase::triggerPropertyKey"), value_type: KeyedPropertyValueType::Callback, mix_behavior: KeyedPropertyMixBehavior::Discrete, key_frames: vec![key] };
                    keyed_objects.push(KeyedObject { id: format!("{id}.o{local_id}"), object_key: fired(*local_id), keyed_properties: vec![keyed] });
                }
                Some(Cued { fired: None, .. }) => return Err(self.fault("an animation's cue with no event written")),
                None => {}
            }
            if recording_block.is_some() {
                recording_root_timeline = Some(u32::try_from(timelines.len()).unwrap_or(u32::MAX));
            }
            timelines.push(timeline(name.clone(), display_name, (motion.fps, motion.speed, motion.quantize), motion.duration, loop_value, motion.work, keyed_objects));
            if recording_block.is_some() {
                continue;
            }
            if let Some(follow) = &motion.follow {
                let Some(record) = follow.record else {
                    if self.stopped() {
                        continue;
                    }
                    return Err(self.fault("a scroll-followed animation with no follow record"));
                };
                followed.push((name, record));
                continue;
            }
            let state = |state: &str| format!("{name}.{state}");
            let animated = |id: String, animation: String| LayerState::Animation { id, animation_id: Some(animation), speed: None, random: None, reset: None, fire_actions: Vec::new() };
            let mut states = vec![
                LayerState::Entry { id: state("entry"), random: None, reset: None, fire_actions: Vec::new() },
                LayerState::Any { id: state("any"), random: None, reset: None, fire_actions: Vec::new() },
                LayerState::Exit { id: state("exit"), random: None, reset: None, fire_actions: Vec::new() },
            ];
            let mut transitions = Vec::new();
            // A delay holds each keyed property at its opening frame until the play begins.
            if motion.delay > 0.0 {
                let wait = state("wait");
                timelines.push(timeline(wait.clone(), wait.clone(), MS, motion.delay, 0, None, objects(&wait, wait_keys)));
                states.push(animated(state("waiting"), wait));
                transitions.push(transition(state("waits"), state("entry"), state("waiting"), false));
                transitions.push(transition(state("starts"), state("waiting"), state("playing"), true));
            } else {
                transitions.push(transition(state("starts"), state("entry"), state("playing"), false));
            }
            states.push(animated(state("playing"), name.clone()));
            if !motion.infinite {
                once = true;
                let restoring = state("rest");
                timelines.push(timeline(restoring.clone(), restoring.clone(), MS, 1.0, 0, None, objects(&restoring, rest)));
                states.push(animated(state("restoring"), restoring));
                // Its end: held still with its own values back, where it
                // fires its event when it has one.
                let fire_actions = match &motion.ends {
                    Some((_, Some(local_id))) => {
                        object_ids.insert(fired(*local_id), *local_id);
                        vec![StateFireAction::FireEvent { id: state("ended.fire"), event_object_key: fired(*local_id), occurs: Some(StateFireOccurs::AtStart) }]
                    }
                    Some((_, None)) => return Err(self.fault("an animation's end with no event written")),
                    None => Vec::new(),
                };
                states.push(LayerState::Animation { id: state("done"), animation_id: Some(STILL.to_owned()), speed: None, random: None, reset: None, fire_actions });
                transitions.push(transition(state("ends"), state("playing"), state("restoring"), true));
                transitions.push(transition(state("restored"), state("restoring"), state("done"), true));
            }
            self.meter.charge(states.len().saturating_add(transitions.len()));
            layers.push(StateMachineLayer { id: format!("{name}.layer"), name: Some(name), states, transitions });
        }
        if once {
            timelines.push(timeline(STILL.to_owned(), STILL.to_owned(), MS, 0.0, 0, None, Vec::new()));
        }
        let mut inputs = Vec::new();
        if let Some(animator) = animator {
            if board.animator_by_command {
                let pending = self.build_command_animator(board, keys, component, component_file, component_name, animator, stated, styles)?;
                board.made_motions.push(pending);
            } else {
                let mut graph = Graph { timelines: &mut timelines, layers: &mut layers, inputs: &mut inputs, object_ids: &mut object_ids };
                self.animator_layers(board, animator, stated, styles, &mut graph)?;
            }
        }
        let state_machines = if layers.is_empty() && inputs.is_empty() {
            Vec::new()
        } else {
            let machine_name = (animator.is_some() && !board.animator_by_command).then(|| {
                if component_file.is_empty() {
                    format!("{component_name}::animator")
                } else {
                    format!("{component_file}::{component_name}::animator")
                }
            });
            vec![StateMachine { id: "machine".to_owned(), name: machine_name, artboard_id: None, inputs, layers }]
        };
        if !timelines.is_empty() || !state_machines.is_empty() {
            let snapshot = AnimationGraphSnapshot {
                linear_animations: timelines,
                state_machines,
            };
            let animation_key = keys.get("LinearAnimationBase");
            let prior_animations: u32 = if followed.is_empty() {
                0
            } else {
                u32::try_from(self.m().each(&board.timelines).filter(|record| record.type_key == animation_key).count()).unwrap_or(u32::MAX)
            };
            self.graph(board, keys, &snapshot, &object_ids, "animations")?;
            if !followed.is_empty() {
                let name_key = keys.get("AnimationBase::namePropertyKey");
                let animation_id_key = keys.get("AnimationFollowBase::animationIdPropertyKey");
                let recording_root_pos = recording_root_timeline.map(|idx| prior_animations.saturating_add(idx));
                let mut indices: HashMap<String, u32> = HashMap::new();
                let mut nth = 0u32;
                for record in self.m().each(&board.timelines) {
                    if record.type_key == animation_key {
                        if recording_root_pos != Some(nth)
                            && let Some(V::String(name)) = record.properties.iter().find(|one| one.key == name_key).map(|one| &one.value) // unmetered: a timeline's few properties
                        {
                            indices.insert(name.clone(), nth);
                        }
                        nth = nth.saturating_add(1);
                    }
                }
                for (name, record) in self.m().each(followed) {
                    let Some(&index) = indices.get(&name) else {
                        return Err(self.fault("a scroll-followed animation with no timeline written"));
                    };
                    board.put(record, animation_id_key, V::Uint(index));
                }
            }
        }
        Ok(())
    }

    /// The layers of the component's `animator`, after its elements'
    /// animations' in its one machine, with `stated`, the tracks of the
    /// elements its states' blocks name. Each state is a timeline of its
    /// own, played as its `animation=` writes (its block's frame rate,
    /// speed and quantize, as an element's), holding every element its
    /// block names; one that plays once holds its last frame, as a state does, and puts
    /// nothing back. A state that runs an action as it starts fires its
    /// event there ([`state_event`]). Each `to` line is a transition: its
    /// `when=` a condition on an input of the machine the plan writes
    /// ([`move_input`]), equal to 1 while it holds; its `duration=` the
    /// mix, in milliseconds; its `exit-time=` how far through the state
    /// it leaves the move waits.
    fn animator_layers(&mut self, board: &Board<'p>, animator: &'p AnimatorDecl, stated: Vec<Motion<'p>>, styles: &BTreeMap<u32, u32>, graph: &mut Graph<'_>) -> Gen {
        let program = self.program;
        let moves = animator.moves();
        let mut waits: Vec<Option<String>> = Vec::with_capacity(moves.len());
        for (place, (_, _, one)) in self.m().each(moves.iter().enumerate()) {
            let wait = one.when.as_ref().map(|_| move_input(place));
            if let Some(input) = &wait {
                self.meter.charge(input.len());
                graph.inputs.push(StateMachineInput::Number { id: input.clone(), name: input.clone(), default_value: None });
            }
            waits.push(wait);
        }
        for (at, layer) in self.m().each(animator.layers.iter().enumerate()) {
            for (place, state) in self.m().each(layer.states.iter().enumerate()) {
                match &state.kind {
                    crate::checked::AnimatorStateKind::Animation { .. } | crate::checked::AnimatorStateKind::Empty { .. } => {}
                    crate::checked::AnimatorStateKind::Blend1D { .. } => {
                        let name = blend_input(at, place);
                        self.meter.charge(name.len());
                        graph.inputs.push(StateMachineInput::Number { id: name.clone(), name, default_value: Some(0.0) });
                    }
                    crate::checked::AnimatorStateKind::BlendDirect { entries } => {
                        for (e_idx, entry) in self.m().each(entries.iter().enumerate()) {
                            if matches!(entry.weight, crate::checked::MixWeight::Expr(_)) {
                                let name = mix_input(at, place, e_idx);
                                self.meter.charge(name.len());
                                graph.inputs.push(StateMachineInput::Number { id: name.clone(), name, default_value: Some(0.0) });
                            }
                        }
                    }
                }
            }
        }
        let mut stated = stated;
        for (at, layer) in self.m().each(animator.layers.iter().enumerate()) {
            // How much faster than real time each state's timeline plays.
            let mut speeds = Vec::with_capacity(layer.states.len());
            let name = format!("animator.{at}");
            let named = |one: &str| format!("{name}.{one}");
            let played = |place: usize| format!("{name}.s{place}");
            let mut states = vec![
                LayerState::Entry { id: named("entry"), random: layer.entry_random, reset: layer.entry_reset, fire_actions: Vec::new() },
                LayerState::Any { id: named("any"), random: layer.any_random, reset: layer.any_reset, fire_actions: Vec::new() },
                LayerState::Exit { id: named("exit"), random: None, reset: None, fire_actions: Vec::new() },
            ];
            for (place, one) in self.m().each(layer.states.iter().enumerate()) {
                let id = played(place);
                let fire_actions = match (&one.entered, self.m().each(&board.entered).find(|(of, _)| *of == (at, place))) {
                    (None, _) => Vec::new(),
                    (Some(_), Some((_, local_id))) => {
                        let key = format!("e{local_id}");
                        graph.object_ids.insert(key.clone(), *local_id);
                        vec![StateFireAction::FireEvent { id: format!("{id}.fire"), event_object_key: key, occurs: Some(StateFireOccurs::AtStart) }]
                    }
                    (Some(_), None) => return Err(self.fault("a state that runs an action with no event written")),
                };
                match &one.kind {
                    crate::checked::AnimatorStateKind::Animation { animation, speed } => {
                        let Some(block) = program.keyframes.get(animation.keyframes) else {
                            return Err(self.fault("a state's animation of no `keyframes` block"));
                        };
                        let frames = animation.frames(block);
                        speeds.push(frames.speed * speed.unwrap_or(1.0));
                        let mut tracks = Vec::new();
                        let mut rest = Vec::new();
                        for motion in self.m().each(core::mem::take(&mut stated)) {
                            if motion.clock == animation.clock { tracks.extend(motion.tracks) } else { rest.push(motion) }
                        }
                        stated = rest;
                        let mut keyed_objects = self.keyed_tracks(&id, &tracks, styles, graph.object_ids)?;
                        self.append_scene_haptic_track(&mut keyed_objects, &id, animation, block, styles, graph.object_ids);
                        let loop_value = match (animation.infinite, animation.alternate) {
                            (false, _) => 0,
                            (true, false) => 1,
                            (true, true) => 2,
                        };
                        graph.timelines.push(LinearAnimation {
                            id: id.clone(),
                            name: Some(id.clone()),
                            artboard_id: None,
                            fps: frames.fps,
                            duration: frames.duration,
                            speed: frames.speed,
                            loop_value,
                            enable_work_area: frames.work.map(|_| true),
                            work_start: frames.work.map(|(start, _)| start),
                            work_end: frames.work.map(|(_, end)| end),
                            quantize: block.quantize.then_some(true),
                            keyed_objects,
                        });
                        states.push(LayerState::Animation {
                            id: format!("{id}.state"),
                            animation_id: Some(id),
                            speed: *speed,
                            random: one.random,
                            reset: one.reset,
                            fire_actions,
                        });
                    }
                    // A state that plays nothing plays a timeline that keys
                    // nothing: each element holds as it is, and the engine
                    // goes on through a move from it that already holds
                    // ([`still_timeline`]).
                    // At unit speed whatever `speed=` says: it is kept in
                    // the source for a block the state is given later, and
                    // the timeline must run out for the engine to go on.
                    crate::checked::AnimatorStateKind::Empty { .. } => {
                        speeds.push(1.0);
                        graph.timelines.push(still_timeline(&id));
                        states.push(LayerState::Animation {
                            id: format!("{id}.state"),
                            animation_id: Some(id),
                            speed: None,
                            random: one.random,
                            reset: one.reset,
                            fire_actions,
                        });
                    }
                    crate::checked::AnimatorStateKind::Blend1D { entries, .. } => {
                        speeds.push(1.0);
                        let mut blend_anims = Vec::with_capacity(entries.len());
                        for (e_idx, entry) in self.m().each(entries.iter().enumerate()) {
                            let Some(block) = program.keyframes.get(entry.animation.keyframes) else {
                                return Err(self.fault("a blend entry's animation of no `keyframes` block"));
                            };
                            let frames = entry.animation.frames(block);
                            let mut tracks = Vec::new();
                            let mut rest = Vec::new();
                            for motion in self.m().each(core::mem::take(&mut stated)) {
                                if motion.clock == entry.animation.clock { tracks.extend(motion.tracks) } else { rest.push(motion) }
                            }
                            stated = rest;
                            let anim_id = format!("{id}.b{e_idx}");
                            let mut keyed_objects = self.keyed_tracks(&anim_id, &tracks, styles, graph.object_ids)?;
                            self.append_scene_haptic_track(&mut keyed_objects, &anim_id, &entry.animation, block, styles, graph.object_ids);
                            let loop_value = match (entry.animation.infinite, entry.animation.alternate) {
                                (false, _) => 0,
                                (true, false) => 1,
                                (true, true) => 2,
                            };
                            graph.timelines.push(LinearAnimation {
                                id: anim_id.clone(),
                                name: Some(anim_id.clone()),
                                artboard_id: None,
                                fps: frames.fps,
                                duration: frames.duration,
                                speed: frames.speed,
                                loop_value,
                                enable_work_area: frames.work.map(|_| true),
                                work_start: frames.work.map(|(start, _)| start),
                                work_end: frames.work.map(|(_, end)| end),
                                quantize: block.quantize.then_some(true),
                                keyed_objects,
                            });
                            blend_anims.push(BlendAnimation1D {
                                id: format!("{anim_id}.ba"),
                                animation_id: anim_id,
                                value: entry.position,
                            });
                        }
                        states.push(LayerState::Blend1D {
                            id: format!("{id}.state"),
                            value: BlendValueSource::StateMachineInput { input_id: blend_input(at, place) },
                            animations: blend_anims,
                            random: one.random,
                            reset: one.reset,
                            fire_actions,
                        });
                    }
                    crate::checked::AnimatorStateKind::BlendDirect { entries } => {
                        speeds.push(1.0);
                        let mut blend_anims = Vec::with_capacity(entries.len());
                        for (e_idx, entry) in self.m().each(entries.iter().enumerate()) {
                            let Some(block) = program.keyframes.get(entry.animation.keyframes) else {
                                return Err(self.fault("a mix entry's animation of no `keyframes` block"));
                            };
                            let frames = entry.animation.frames(block);
                            let mut tracks = Vec::new();
                            let mut rest = Vec::new();
                            for motion in self.m().each(core::mem::take(&mut stated)) {
                                if motion.clock == entry.animation.clock { tracks.extend(motion.tracks) } else { rest.push(motion) }
                            }
                            stated = rest;
                            let anim_id = format!("{id}.x{e_idx}");
                            let mut keyed_objects = self.keyed_tracks(&anim_id, &tracks, styles, graph.object_ids)?;
                            self.append_scene_haptic_track(&mut keyed_objects, &anim_id, &entry.animation, block, styles, graph.object_ids);
                            let loop_value = match (entry.animation.infinite, entry.animation.alternate) {
                                (false, _) => 0,
                                (true, false) => 1,
                                (true, true) => 2,
                            };
                            graph.timelines.push(LinearAnimation {
                                id: anim_id.clone(),
                                name: Some(anim_id.clone()),
                                artboard_id: None,
                                fps: frames.fps,
                                duration: frames.duration,
                                speed: frames.speed,
                                loop_value,
                                enable_work_area: frames.work.map(|_| true),
                                work_start: frames.work.map(|(start, _)| start),
                                work_end: frames.work.map(|(_, end)| end),
                                quantize: block.quantize.then_some(true),
                                keyed_objects,
                            });
                            let mix = match &entry.weight {
                                crate::checked::MixWeight::Literal(v) => BlendValueSource::Literal { value: *v * 100.0 },
                                crate::checked::MixWeight::Expr(_) => BlendValueSource::StateMachineInput { input_id: mix_input(at, place, e_idx) },
                            };
                            blend_anims.push(BlendAnimationDirect {
                                id: format!("{anim_id}.bd"),
                                animation_id: anim_id,
                                mix,
                            });
                        }
                        states.push(LayerState::BlendDirect {
                            id: format!("{id}.state"),
                            animations: blend_anims,
                            random: one.random,
                            reset: one.reset,
                            fire_actions,
                        });
                    }
                }
            }
            let mut transitions = Vec::new();
            for (place, ((_, from, one), wait)) in self.m().each(moves.iter().zip(&waits).enumerate()).filter(|(_, ((of, _, _), _))| *of == at) {
                let speed = match from {
                    MoveFrom::State(state) => speeds.get(*state).copied().unwrap_or(1.0),
                    MoveFrom::Entry | MoveFrom::Any => 1.0,
                };
                let from = match from {
                    MoveFrom::Entry => named("entry"),
                    MoveFrom::Any => named("any"),
                    MoveFrom::State(state) => format!("{}.state", played(*state)),
                };
                let (exit_time, exit_time_mode) = match one.exit_time.map(|mark| exit_in_play(mark, speed)) {
                    Some((value, mode)) => (Some(value), Some(mode)),
                    None => (None, None),
                };
                let conditions = match wait {
                    Some(input) => vec![StateTransitionCondition::Input { input_id: input.clone(), comparator: TransitionComparator::Eq, value: Some(1.0_f32.into()) }],
                    None => Vec::new(),
                };
                transitions.push(StateTransition {
                    id: named(&format!("m{place}")),
                    from_state_id: from,
                    to_state_id: format!("{}.state", played(one.to)),
                    conditions,
                    fire_actions: Vec::new(),
                    mix: Some(one.duration as f32),
                    mix_time_mode: None,
                    exit_time,
                    exit_time_mode,
                    random_weight: one.weight.map(|w| w as f32),
                    enable_exit_time: Some(exit_time.is_some()),
                    enable_early_exit: None,
                    pause_on_exit: None,
                    hold: false,
                });
            }
            self.meter.charge(states.len().saturating_add(transitions.len()));
            graph.layers.push(StateMachineLayer { id: named("layer"), name: Some(layer.name.text.clone()), states, transitions });
        }
        if !stated.is_empty() {
            return Err(self.fault("an element a state's block names with no state that plays it"));
        }
        Ok(())
    }

    /// The keyed objects of a timeline `of` that plays `tracks`: each record
    /// they key, in the order first keyed, with its keyed properties.
    fn keyed_tracks(&mut self, of: &str, tracks: &[Track<'p>], styles: &BTreeMap<u32, u32>, object_ids: &mut HashMap<String, u32>) -> Result<Vec<KeyedObject>, Stop> {
        let mut played: Vec<(u32, Vec<KeyedProperty>)> = Vec::new();
        for (place, track) in self.m().each(tracks.iter().enumerate()) {
            let local_id = match track.object {
                Aimed::Record(local_id) => Some(local_id),
                Aimed::StyleOf(at) => styles.get(&at).copied(),
                Aimed::Made { .. } => None,
            };
            let Some(local_id) = local_id else {
                return Err(self.fault("an animation that keys the layout style of no box"));
            };
            object_ids.insert(format!("o{local_id}"), local_id);
            let id = format!("{of}.{place}");
            let mut key_frames = Vec::new();
            let mut value_type = KeyedPropertyValueType::Number;
            for (nth, (at, value, curve)) in self.m().each(track.keys.iter().enumerate()) {
                let Some(key) = key_frame(format!("{id}.{nth}"), *at, value, curve.clone()) else {
                    return Err(self.fault("an animation that keys a property that is no number or color"));
                };
                value_type = key.value_type.clone();
                key_frames.push(key);
            }
            // A word is held, never mixed.
            let mix_behavior = if value_type == KeyedPropertyValueType::Uint { KeyedPropertyMixBehavior::Discrete } else { KeyedPropertyMixBehavior::Interpolate };
            let keyed = KeyedProperty { id, property_key: track.key, value_type, mix_behavior, key_frames };
            self.meter.charge(played.len().saturating_add(1));
            match played.iter_mut().find(|(object, _)| *object == local_id) { // unmetered: charged above
                Some((_, properties)) => properties.push(keyed),
                None => played.push((local_id, vec![keyed])),
            }
        }
        Ok(played
            .into_iter() // unmetered: charged as each was keyed
            .map(|(local_id, keyed_properties)| KeyedObject { id: format!("{of}.o{local_id}"), object_key: format!("o{local_id}"), keyed_properties })
            .collect())
    }

    /// Append a `KeyFrameHaptic` track targeting the component's root box when
    /// `block` defines a `haptic` track on the scene-file animator path.
    fn append_scene_haptic_track(
        &self,
        keyed_objects: &mut Vec<KeyedObject>,
        id: &str,
        animation: &Animation,
        block: &KeyframesDecl,
        styles: &BTreeMap<u32, u32>,
        object_ids: &mut HashMap<String, u32>,
    ) {
        let beats = haptic_beats(self.m(), animation, block);
        if beats.is_empty() {
            return;
        }
        let owner = styles.keys().next().copied().unwrap_or(0);
        let key = format!("o{owner}");
        object_ids.insert(key.clone(), owner);
        let prop = haptic_keyed_property(self.m(), id, &beats);
        if let Some(existing) = keyed_objects.iter_mut().find(|ko| ko.object_key == key) { // unmetered: bounded by keyed objects
            existing.keyed_properties.push(prop);
        } else {
            keyed_objects.push(KeyedObject {
                id: format!("{id}.o{owner}"),
                object_key: key,
                keyed_properties: vec![prop],
            });
        }
    }
}

/// What [`Emit::animator_layers`] adds to the machine the artboard's
/// animations are built into.
struct Graph<'g> {
    timelines: &'g mut Vec<LinearAnimation>,
    layers: &'g mut Vec<StateMachineLayer>,
    inputs: &'g mut Vec<StateMachineInput>,
    object_ids: &'g mut HashMap<String, u32>,
}

/// One property of one object inside a command-made element keyed by an exit
/// animation.
pub(super) struct MadeExitTrack {
    /// Object position within the `Made` element's `description.objects`.
    pub(super) position: u32,
    /// Engine property key to animate.
    pub(super) key: u16,
    /// Bounded keyframes `(frame, value, interpolation)`.
    pub(super) keys: Vec<(f32, V, KeyFrameInterpolation)>,
    /// Resting value, used when `delay > 0` to hold from the start until the
    /// exit begins.
    pub(super) resting: Option<V>,
}

/// One command-made element's own `-primer-exit-animation=`, ready to be lowered
/// into `primer_plan::ExitObject`s once element ids are assigned in `made_rows`.
pub(super) struct MadeExitMotion {
    pub(super) clock: usize,
    pub(super) duration: f32,
    pub(super) delay: f32,
    pub(super) work: Option<(f32, f32)>,
    pub(super) fps: f32,
    pub(super) speed: f32,
    pub(super) quantize: bool,
    pub(super) tracks: Vec<MadeExitTrack>,
    pub(super) haptics: Vec<HapticBeat>,
    pub(super) haptic_owner_position: Option<u32>,
}

impl<'p> Emit<'p> {
    /// Build the [`MadeExitMotion`] for a command-made element's own
    /// `-primer-exit-animation=`, plus any tracks from headings it joins on other
    /// elements' exit animations (`element.exit_joins`). Keyed `visibility` and
    /// ranged headings (`from=` / `to=`) are registered on `board.veils` so
    /// [`Self::veiled`] propagates them to inheriting descendants.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn made_exit(
        &mut self,
        board: &mut Board<'p>,
        keys: &Keys,
        viewed: &Viewed<'p>,
        element: &'p ElementDecl,
        drawn: Drawn,
        graphics: &GraphicsDrawn,
        description: &element::Description<'p>,
        base: u32,
        parted: Option<&PartRecords>,
        current: Option<u32>,
        inherits: Inherits<'_>,
        worked: &[Target],
    ) -> Result<(Option<MadeExitMotion>, Vec<(usize, Vec<MadeExitTrack>)>), Stop> {
        let own = match &element.exit_animation {
            Some(animation) => {
                let Some(block) = self.program.keyframes.get(animation.keyframes) else {
                    return Err(self.fault("an exit animation of no `keyframes` block"));
                };
                self.veil_keyed(board, viewed, element, animation, drawn, inherits, true)?;
                let frames = animation.frames(block);
                let gjoin = element.graphics_keys.iter().find(|j| j.own && j.animation.clock == animation.clock); // unmetered: few graphics joins per element
                let tracks = self.made_exit_tracks_for(keys, viewed, element, animation, gjoin, drawn, graphics, description, base, parted, current, inherits, worked)?;
                let haptics = haptic_beats(self.m(), animation, block);
                let haptic_owner_position = (!haptics.is_empty()).then(|| drawn.at.checked_sub(base)).flatten();
                Some(MadeExitMotion {
                    clock: animation.clock,
                    duration: frames.duration,
                    delay: frames.delay,
                    work: frames.work,
                    fps: frames.fps,
                    speed: frames.speed,
                    quantize: block.quantize,
                    tracks,
                    haptics,
                    haptic_owner_position,
                })
            }
            None => None,
        };
        let mut joined = Vec::new();
        for animation in self.m().each(&element.exit_joins) {
            self.veil_keyed(board, viewed, element, animation, drawn, inherits, true)?;
            let tracks = self.made_exit_tracks_for(keys, viewed, element, animation, None, drawn, graphics, description, base, parted, current, inherits, worked)?;
            if !tracks.is_empty() {
                joined.push((animation.clock, tracks));
            }
        }
        Ok((own, joined))
    }

    #[allow(clippy::too_many_arguments)]
    fn made_exit_tracks_for(
        &mut self,
        keys: &Keys,
        viewed: &Viewed<'p>,
        element: &'p ElementDecl,
        animation: &'p Animation,
        gjoin: Option<&'p GraphicsKeyJoin>,
        drawn: Drawn,
        graphics: &GraphicsDrawn,
        description: &element::Description<'p>,
        base: u32,
        parted: Option<&PartRecords>,
        current: Option<u32>,
        inherits: Inherits<'_>,
        worked: &[Target],
    ) -> Result<Vec<MadeExitTrack>, Stop> {
        let program = self.program;
        let Some(block) = program.keyframes.get(animation.keyframes) else {
            return Err(self.fault("an exit animation of no `keyframes` block"));
        };
        let meter = self.m();
        let tag = element.tag.text.as_str();
        let end = block.length().unwrap_or(100.0);
        let frames = animation.frames(block);
        let duration = frames.duration;
        let has_delay = frames.delay > 0.0;
        let keyed_frames = gjoin.map_or_else(|| animation.keyed(block), |j| j.box_frames.as_slice());
        let style_pos = |box_local: u32| -> Option<u32> {
            let box_pos = usize::try_from(box_local.checked_sub(base)?).ok()?;
            let styles = description.objects.get(description.styles..)?;
            let offset = meter.each(styles.iter().enumerate()).find_map(|(i, obj)| (obj.parent == Some(box_pos)).then_some(i))?;
            u32::try_from(description.styles.saturating_add(offset)).ok()
        };
        let held_in_desc = |pos: u32, key: u16| -> Option<V> {
            let obj = description.objects.get(usize::try_from(pos).ok()?)?;
            meter.each(&obj.constants).find_map(|c| match (&c.value, c.key == key) {
                (element::Held::Value(v), true) => Some(v.clone()),
                _ => None,
            })
        };
        let mut tracks = Vec::new();
        for (name, first, last) in self.m().each(keyed(meter, keyed_frames)) {
            if name == words::VISIBILITY {
                continue;
            }
            if words::PART_PAINT_KEYED.contains(&name) {
                let (Some(svg), Some(records)) = (&element.svg, parted) else { continue };
                let Some(paint) = meter.each(&svg.keyed).find(|paint| paint.property == name) else { continue };
                let mut written: Vec<(f32, Option<&'p KeyValue>, Curve)> = Vec::new();
                for one in meter.each(keyed_frames) {
                    for key in meter.each(&one.keys).filter(|key| key.property == name) {
                        written.push((animation.key(block, one.at), Some(&key.value), one.curve.unwrap_or(animation.curve)));
                    }
                }
                if first > 0.0 {
                    written.insert(0, (0.0, None, animation.curve));
                }
                if last < end {
                    written.push((duration, None, Curve::Linear));
                }
                let landed = landed(meter, written);
                let mut places: Vec<(u32, u16, Vec<(f32, V, Curve, bool)>, V, Option<ValueKind>)> = Vec::new();
                match name {
                    "stroke-dasharray" | "stroke-dashoffset" => {
                        let engine = |paint: ShapePaint| match paint {
                            ShapePaint::Dash(ShapeDash { pattern: DashPattern::Pair(on, off), offset, .. }) => Some([on - offset, off]),
                            _ => None,
                        };
                        for target in meter.each(&paint.shapes) {
                            let Some(ids) = records.shapes.get(&target.part).and_then(|shapes| shapes.get(target.shape)) else {
                                return Err(self.fault("a keyed dash's shape with no records"));
                            };
                            let Some((dash, gap)) = ids.dashes else {
                                if self.stopped() {
                                    return Ok(Vec::new());
                                }
                                return Err(self.fault("a keyed dash's stroke with no dash object"));
                            };
                            let Some(resting) = engine(target.rest) else {
                                return Err(self.fault("a keyed dash that rests at no dash and gap"));
                            };
                            let (mut dashes, mut gaps) = (Vec::new(), Vec::new());
                            for (at, value, curve) in meter.each(&landed) {
                                let drawn = match value {
                                    Some(KeyValue::Part(value)) => meter.each(&paint.values).position(|one| one == value).and_then(|nth| target.keyed.get(nth)).copied().and_then(engine),
                                    Some(KeyValue::Look(_) | KeyValue::Path(_)) => return Err(self.fault("a part's dash read as the look's")),
                                    None => Some(resting),
                                };
                                let Some([on, off]) = drawn else {
                                    return Err(self.fault("a keyed dash of no dash and gap"));
                                };
                                dashes.push((*at, V::Double(stored(on)), *curve, false));
                                gaps.push((*at, V::Double(stored(off)), *curve, false));
                            }
                            let length = keys.get("DashBase::lengthPropertyKey");
                            places.push((dash, length, dashes, V::Double(stored(resting[0])), Some(ValueKind::Size)));
                            if name == "stroke-dasharray" {
                                places.push((gap, length, gaps, V::Double(stored(resting[1])), Some(ValueKind::Size)));
                            }
                        }
                    }
                    "trim-start" | "trim-end" | "trim-offset" => {
                        let prop_key = keys.get(match name {
                            "trim-start" => "TrimPathBase::startPropertyKey",
                            "trim-end" => "TrimPathBase::endPropertyKey",
                            _ => "TrimPathBase::offsetPropertyKey",
                        });
                        for target in meter.each(&paint.shapes) {
                            let Some(ids) = records.shapes.get(&target.part).and_then(|shapes| shapes.get(target.shape)) else {
                                return Err(self.fault("a keyed trim's shape with no records"));
                            };
                            let Some(trim_id) = ids.trim else {
                                continue;
                            };
                            let ShapePaint::Trim(resting) = target.rest else {
                                return Err(self.fault("a keyed trim that rests at no trim value"));
                            };
                            let mut values = Vec::new();
                            for (at, value, curve) in meter.each(&landed) {
                                let val = match value {
                                    Some(KeyValue::Part(crate::checked::PartValue::Trim(v))) => *v,
                                    Some(KeyValue::Part(_)) => return Err(self.fault("a keyed trim with non-trim value")),
                                    Some(KeyValue::Look(_) | KeyValue::Path(_)) => return Err(self.fault("a part's trim read as the look's")),
                                    None => resting,
                                };
                                values.push((*at, V::Double(stored(val)), *curve, false));
                            }
                            let range = (name != "trim-offset").then_some(ValueKind::Fraction);
                            places.push((trim_id, prop_key, values, V::Double(stored(resting)), range));
                        }
                    }
                    "fill" | "stroke" | "stroke-width" => {
                        let drawn_paint = |paint: ShapePaint| -> Option<(V, bool)> {
                            Some(match paint {
                                ShapePaint::None => (V::Color(0), true),
                                ShapePaint::Paint(paint) if paint.current => {
                                    let color = current?;
                                    (V::Color(faded(color, alpha(color) * alpha(paint.color))), false)
                                }
                                ShapePaint::Paint(paint) => (V::Color(paint.color), false),
                                ShapePaint::Width(width) => (V::Double(stored(width)), false),
                                ShapePaint::Dash(_) | ShapePaint::Trim(_) => return None,
                            })
                        };
                        for target in meter.each(&paint.shapes) {
                            let Some(ids) = records.shapes.get(&target.part).and_then(|shapes| shapes.get(target.shape)) else {
                                return Err(self.fault("a keyed paint's shape with no records"));
                            };
                            let (local_id, key) = match (name, ids.fill, ids.stroke) {
                                ("fill", Some(color), _) => (color, "SolidColorBase::colorValuePropertyKey"),
                                ("stroke", _, Some((_, color))) => (color, "SolidColorBase::colorValuePropertyKey"),
                                ("stroke-width", _, Some((stroke, _))) => (stroke, "StrokeBase::thicknessPropertyKey"),
                                _ => continue,
                            };
                            let Some((resting, rests_none)) = drawn_paint(target.rest) else {
                                if self.stopped() {
                                    return Ok(Vec::new());
                                }
                                return Err(self.fault("a keyed paint that rests at no color"));
                            };
                            let mut values = Vec::new();
                            for (at, value, curve) in meter.each(&landed) {
                                let (value, none) = match value {
                                    Some(KeyValue::Part(value)) => {
                                        let walked = meter.each(&paint.values).position(|one| one == value).and_then(|nth| target.keyed.get(nth));
                                        match walked.copied().and_then(drawn_paint) {
                                            Some(drawn) => drawn,
                                            None if self.stopped() => return Ok(Vec::new()),
                                            None => return Err(self.fault("a keyed paint of no color")),
                                        }
                                    }
                                    Some(KeyValue::Look(_) | KeyValue::Path(_)) => return Err(self.fault("a part's paint read as the look's")),
                                    None => (resting.clone(), rests_none),
                                };
                                values.push((*at, value, *curve, none));
                            }
                            let range = (name == "stroke-width").then_some(ValueKind::Size);
                            places.push((local_id, keys.get(key), values, resting, range));
                        }
                    }
                    _ => {}
                }
                for (local_id, key, values, resting, range) in meter.each(places) {
                    let Some(position) = local_id.checked_sub(base) else {
                        return Err(self.fault("an exit paint track keying an object outside its made svg"));
                    };
                    let played = flipped(meter, values);
                    let keys = match range {
                        Some(kind) => bounded(meter, kind, played),
                        None => meter.each(played).map(|(at, value, curve)| (at, value, interpolation(curve))).collect(),
                    };
                    tracks.push(MadeExitTrack { position, key, keys, resting: Some(resting) });
                }
                continue;
            }
            let Some(property) = look::property(name) else {
                return Err(self.fault("a keyed property the look does not hold"));
            };
            let mut written: Vec<(f32, Option<Value>, Curve)> = Vec::new();
            for one in meter.each(keyed_frames) {
                for key in meter.each(&one.keys).filter(|key| key.property == name) {
                    let value = match &key.value {
                        KeyValue::Look(Keyed::Written(shown)) => look::written_out(meter, &program.tokens, property, tag, shown, inherits),
                        KeyValue::Look(Keyed::Worked(expr)) => self.frame_values.get(&(animation.keyframes, expr.span)).cloned(),
                        KeyValue::Part(_) | KeyValue::Path(_) => return Err(self.fault("a part's value keyed on a box")),
                    };
                    let Some(value) = value else {
                        if self.stopped() {
                            return Ok(Vec::new());
                        }
                        return Err(self.fault("a frame's value that is not worked out"));
                    };
                    written.push((animation.key(block, one.at), Some(value), one.curve.unwrap_or(animation.curve)));
                }
            }
            let (starts, ends) = (first > 0.0, last < end);
            if starts {
                written.insert(0, (0.0, None, animation.curve));
            }
            if ends {
                written.push((duration, None, Curve::Linear));
            }
            let landed = landed(meter, written);
            let needs_rest = landed.iter().any(|(_, value, _)| value.is_none()); // unmetered: charged as each was landed
            for aim in self.m().each(property.aims) {
                let key = keys.get(aim.key);
                let mut places: Vec<(u32, u32, ValueKind)> = Vec::new();
                if aim.record == Record::Style {
                    if let Some(pos) = style_pos(drawn.at) {
                        places.push((drawn.at, pos, aim.kind));
                    }
                } else {
                    for local_id in drawn.locals_for_property(aim.record, property.name).into_iter().flatten() { // unmetered: at most four border sides
                        if let Some(pos) = local_id.checked_sub(base) {
                            places.push((local_id, pos, aim.kind));
                        }
                    }
                }
                if let Some(local_id) = drawn.hinted(aim.record)
                    && let Some(pos) = local_id.checked_sub(base)
                {
                    places.push((local_id, pos, aim.kind));
                }
                for (local_id, pos, kind) in meter.each(places) {
                    let is_worked = meter.each(worked).any(|target| target.local_id == local_id && target.property == key);
                    let resting = if needs_rest || (has_delay && !is_worked) {
                        if needs_rest && is_worked {
                            if self.stopped() {
                                return Ok(Vec::new());
                            }
                            return Err(self.fault("an element's resting value worked out under an exit animation that leaves it a frame"));
                        }
                        Some(match held_in_desc(pos, key) {
                            Some(held) => held,
                            None => self.held(viewed, animation.span, name, kind, &property.start(tag))?,
                        })
                    } else {
                        None
                    };
                    let mut values = Vec::new();
                    let mut shadow_none = Vec::new();
                    let shadow_color = matches!(kind, ValueKind::Shadow(ShadowPart::Color) | ValueKind::Filter(FilterPart::DropShadowColor));
                    for (at, value, curve) in meter.each(&landed) {
                        let (held_value, is_none) = match (value, &resting) {
                            (Some(value), _) => {
                                let held_v = self.held(viewed, animation.span, name, kind, value)?;
                                let none = shadow_color && (matches!(value, Value::Text(text) if text.trim() == words::NONE) || matches!(held_v, V::Color(0)));
                                (held_v, none)
                            }
                            (None, Some(resting)) => (resting.clone(), shadow_color && matches!(resting, V::Color(0))),
                            (None, None) => return Err(self.fault("a frame left to a resting value not read")),
                        };
                        values.push((*at, held_value, *curve));
                        if shadow_color {
                            shadow_none.push(is_none);
                        }
                    }
                    if shadow_color {
                        recolor_none_shadows(meter, &mut values, &shadow_none);
                    }
                    tracks.push(MadeExitTrack {
                        position: pos,
                        key,
                        keys: bounded(meter, kind, values),
                        resting,
                    });
                }
            }
        }
        if let Some(gjoin) = gjoin {
            let lookup = |meter: &Meter, object: Aimed, key: u16| {
                let pos = match object {
                    Aimed::Record(local_id) => usize::try_from(local_id.checked_sub(base)?).ok()?,
                    Aimed::StyleOf(at) => {
                        let box_pos = usize::try_from(at.checked_sub(base)?).ok()?;
                        description.style_of(box_pos)?
                    }
                    Aimed::Made { position, .. } => usize::try_from(position).ok()?,
                };
                description.holds(meter, pos, key).cloned()
            };
            let gfx_tracks = self.graphics_join_tracks(keys, viewed, element, gjoin, graphics, inherits, &lookup)?;
            for track in self.m().each(gfx_tracks) {
                let pos = match track.object {
                    Aimed::Record(local_id) => local_id.checked_sub(base),
                    Aimed::Made { position, .. } => Some(position),
                    Aimed::StyleOf(_) => None,
                };
                let Some(position) = pos else {
                    return Err(self.fault("a graphics exit animation keying an object outside its made element"));
                };
                tracks.push(MadeExitTrack {
                    position,
                    key: track.key,
                    keys: track.keys,
                    resting: track.own,
                });
            }
        }
        Ok(tracks)
    }

    /// Encode one or more exit [`MadeExitMotion`]s belonging to a leaving root's
    /// subtree into a single one-shot `LinearAnimation` definition and register
    /// it on `root_element` in `self.b`. A single motion preserves its authored
    /// `fps`, `speed`, `work`, and `quantize`; multiple independent exit motions
    /// in the same arm are merged onto one 1000-fps millisecond timeline whose
    /// duration covers the longest exit so every child finishes before drop.
    #[allow(clippy::type_complexity)]
    pub(super) fn emit_made_exits(
        &mut self,
        keys: &Keys,
        root_element: primer_plan::ElementId,
        group: &[(primer_plan::ElementId, &MadeExitMotion, Vec<(primer_plan::ElementId, &MadeExitTrack)>)],
    ) -> Gen {
        use primer_plan::{EngineValue as E, ExitObject, ExitTargetRow};
        if group.is_empty() {
            return Ok(());
        }

        let (fps, duration, speed, work, quantize, resolved, resolved_haptics) = resolve_exit_group(self.m(), group);

        if (resolved.is_empty() && resolved_haptics.is_empty()) || self.meter.out() {
            return Ok(());
        }

        // 1. Collect unique interpolators first (positions `0..interps.len()`):
        //    cubic ease, cubic value, spring bounce, and elastic.
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum ExitInterp {
            CubicEase([u32; 4]),
            CubicValue([u32; 4]),
            SpringBounce(u32),
            Elastic { easing: u32, amplitude: u32, period: u32 },
        }
        let interp_of = |interp: &KeyFrameInterpolation| -> Option<ExitInterp> {
            match *interp {
                KeyFrameInterpolation::Cubic { x1, y1, x2, y2 } => Some(ExitInterp::CubicEase([x1.to_bits(), y1.to_bits(), x2.to_bits(), y2.to_bits()])),
                KeyFrameInterpolation::CubicValue { x1, y1, x2, y2 } => Some(ExitInterp::CubicValue([x1.to_bits(), y1.to_bits(), x2.to_bits(), y2.to_bits()])),
                KeyFrameInterpolation::Spring { strength } => Some(ExitInterp::SpringBounce(strength.to_bits())),
                KeyFrameInterpolation::Bouncy { strength } => {
                    let p = if strength.is_nan() { 0.5 } else { strength.clamp(0.0, 1.0) };
                    let bounce = 0.37 + 0.40 * p - 0.13 * p * p;
                    Some(ExitInterp::SpringBounce(bounce.to_bits()))
                }
                KeyFrameInterpolation::Elastic { easing, amplitude, period } => {
                    let easing_code = match easing {
                        KeyFrameElasticEasing::In => 0u32,
                        KeyFrameElasticEasing::Out => 1u32,
                        KeyFrameElasticEasing::InOut => 2u32,
                    };
                    Some(ExitInterp::Elastic {
                        easing: easing_code,
                        amplitude: amplitude.to_bits(),
                        period: period.to_bits(),
                    })
                }
                KeyFrameInterpolation::Hold | KeyFrameInterpolation::Linear => None,
            }
        };
        let mut interps: Vec<ExitInterp> = Vec::new();
        for track in self.m().each(&resolved) {
            for (_, _, interp) in self.m().each(&track.frames) {
                if let Some(entry) = interp_of(interp) {
                    self.meter.charge(interps.len().saturating_add(1));
                    if !interps.contains(&entry) { // unmetered: charged above
                        interps.push(entry);
                    }
                }
            }
        }

        // 2. Group visual and haptic tracks by target `(element, position)` so each target gets one slot.
        let mut targets: Vec<ExitTargetRow> = Vec::new();
        let mut grouped: Vec<Vec<&ResolvedTrack>> = Vec::new();
        let mut grouped_haptics: Vec<Vec<&ResolvedHapticTrack>> = Vec::new();
        for track in self.m().each(&resolved) {
            self.meter.charge(targets.len().saturating_add(1));
            let row = ExitTargetRow { element: track.element, position: track.position };
            match targets.iter().position(|existing| *existing == row) { // unmetered: charged above
                Some(slot) => {
                    if let Some(list) = grouped.get_mut(slot)
                        && !list.iter().any(|existing| existing.key == track.key) // unmetered: small per-slot property list
                    {
                        list.push(track);
                    }
                }
                None => {
                    targets.push(row);
                    grouped.push(vec![track]);
                    grouped_haptics.push(Vec::new());
                }
            }
        }
        for htrack in self.m().each(&resolved_haptics) {
            self.meter.charge(targets.len().saturating_add(1));
            let row = ExitTargetRow { element: htrack.element, position: htrack.position };
            match targets.iter().position(|existing| *existing == row) { // unmetered: charged above
                Some(slot) => {
                    if let Some(list) = grouped_haptics.get_mut(slot) {
                        list.push(htrack);
                    }
                }
                None => {
                    targets.push(row);
                    grouped.push(Vec::new());
                    grouped_haptics.push(vec![htrack]);
                }
            }
        }

        // 3. Build object list: interpolators, LinearAnimation, then KeyedObject -> KeyedProperty -> KeyFrame*.
        let mut objects_constants: Vec<(u16, Vec<(u16, E)>)> = Vec::new();
        let cubic_ease_type = keys.get("CubicEaseInterpolatorBase");
        let cubic_value_type = keys.get("CubicValueInterpolatorBase");
        let (x1_k, y1_k, x2_k, y2_k) = (
            keys.get("CubicInterpolatorBase::x1PropertyKey"),
            keys.get("CubicInterpolatorBase::y1PropertyKey"),
            keys.get("CubicInterpolatorBase::x2PropertyKey"),
            keys.get("CubicInterpolatorBase::y2PropertyKey"),
        );
        let spring_type = keys.get("SpringInterpolatorBase");
        let spring_bounce_k = keys.get("SpringInterpolatorBase::bouncePropertyKey");
        let elastic_type = keys.get("ElasticInterpolatorBase");
        let (elastic_easing_k, elastic_amp_k, elastic_period_k) = (
            keys.get("ElasticInterpolatorBase::easingValuePropertyKey"),
            keys.get("ElasticInterpolatorBase::amplitudePropertyKey"),
            keys.get("ElasticInterpolatorBase::periodPropertyKey"),
        );
        for &entry in self.m().each(&interps) {
            match entry {
                ExitInterp::CubicEase(bits) => objects_constants.push((
                    cubic_ease_type,
                    vec![
                        (x1_k, E::Number(f32::from_bits(bits[0]))),
                        (y1_k, E::Number(f32::from_bits(bits[1]))),
                        (x2_k, E::Number(f32::from_bits(bits[2]))),
                        (y2_k, E::Number(f32::from_bits(bits[3]))),
                    ],
                )),
                ExitInterp::CubicValue(bits) => objects_constants.push((
                    cubic_value_type,
                    vec![
                        (x1_k, E::Number(f32::from_bits(bits[0]))),
                        (y1_k, E::Number(f32::from_bits(bits[1]))),
                        (x2_k, E::Number(f32::from_bits(bits[2]))),
                        (y2_k, E::Number(f32::from_bits(bits[3]))),
                    ],
                )),
                ExitInterp::SpringBounce(bounce_bits) => objects_constants.push((
                    spring_type,
                    vec![(spring_bounce_k, E::Number(f32::from_bits(bounce_bits)))],
                )),
                ExitInterp::Elastic { easing, amplitude, period } => objects_constants.push((
                    elastic_type,
                    vec![
                        (elastic_easing_k, E::Unsigned(easing)),
                        (elastic_amp_k, E::Number(f32::from_bits(amplitude))),
                        (elastic_period_k, E::Number(f32::from_bits(period))),
                    ],
                )),
            }
        }

        let definition = u32::try_from(objects_constants.len()).unwrap_or(u32::MAX);
        let mut anim_consts = vec![
            (keys.get("LinearAnimationBase::fpsPropertyKey"), E::Unsigned(fps)),
            (keys.get("LinearAnimationBase::durationPropertyKey"), E::Unsigned(duration)),
            (keys.get("LinearAnimationBase::speedPropertyKey"), E::Number(speed)),
            (keys.get("LinearAnimationBase::loopValuePropertyKey"), E::Unsigned(0)),
        ];
        if let Some((ws, we)) = work {
            anim_consts.push((keys.get("LinearAnimationBase::workStartPropertyKey"), E::Unsigned(ws)));
            anim_consts.push((keys.get("LinearAnimationBase::workEndPropertyKey"), E::Unsigned(we)));
            anim_consts.push((keys.get("LinearAnimationBase::enableWorkAreaPropertyKey"), E::Bool(true)));
        }
        if quantize {
            anim_consts.push((keys.get("LinearAnimationBase::quantizePropertyKey"), E::Bool(true)));
        }
        objects_constants.push((keys.get("LinearAnimationBase"), anim_consts));

        let ko_type = keys.get("KeyedObjectBase");
        let ko_id_k = keys.get("KeyedObjectBase::objectIdPropertyKey");
        let kp_type = keys.get("KeyedPropertyBase");
        let kp_key_k = keys.get("KeyedPropertyBase::propertyKeyPropertyKey");
        let kf_frame_k = keys.get("KeyFrameBase::framePropertyKey");
        let kf_interp_type_k = keys.get("InterpolatingKeyFrameBase::interpolationTypePropertyKey");
        let kf_interp_id_k = keys.get("InterpolatingKeyFrameBase::interpolatorIdPropertyKey");
        let kf_double_type = keys.get("KeyFrameDoubleBase");
        let kf_double_val_k = keys.get("KeyFrameDoubleBase::valuePropertyKey");
        let kf_color_type = keys.get("KeyFrameColorBase");
        let kf_color_val_k = keys.get("KeyFrameColorBase::valuePropertyKey");
        let kf_uint_type = keys.get("KeyFrameUintBase");
        let kf_uint_val_k = keys.get("KeyFrameUintBase::valuePropertyKey");

        let push_kf = |out: &mut Vec<(u16, Vec<(u16, E)>)>, frame: u32, value: &V, interp: &KeyFrameInterpolation, interps: &[ExitInterp]| -> Result<(), Stop> {
            let (kind, val_key, val, discrete) = match value {
                V::Double(n) => (kf_double_type, kf_double_val_k, E::Number(*n), false),
                V::Color(c) => (kf_color_type, kf_color_val_k, E::Color(*c), false),
                V::Uint(u) => (kf_uint_type, kf_uint_val_k, E::Unsigned(*u), true),
                _ => return Err(Stop),
            };
            let mut consts = vec![(kf_frame_k, E::Unsigned(frame)), (val_key, val)];
            if discrete {
                consts.push((kf_interp_type_k, E::Unsigned(0)));
            } else {
                match *interp {
                    KeyFrameInterpolation::Hold => consts.push((kf_interp_type_k, E::Unsigned(0))),
                    KeyFrameInterpolation::Linear => consts.push((kf_interp_type_k, E::Unsigned(1))),
                    _ => {
                        if let Some(entry) = interp_of(interp) {
                            let pos = interps.iter().position(|e| *e == entry).and_then(|p| u32::try_from(p).ok()).unwrap_or(0); // unmetered: small curve list
                            consts.push((kf_interp_type_k, E::Unsigned(2)));
                            consts.push((kf_interp_id_k, E::Object(pos)));
                        } else {
                            consts.push((kf_interp_type_k, E::Unsigned(1)));
                        }
                    }
                }
            }
            out.push((kind, consts));
            Ok(())
        };

        for (slot, (slot_tracks, slot_haptics)) in self.m().each(grouped.into_iter().zip(grouped_haptics).enumerate()) {
            let slot_u32 = u32::try_from(slot).unwrap_or(u32::MAX);
            objects_constants.push((ko_type, vec![(ko_id_k, E::Unsigned(slot_u32))]));
            for track in self.m().each(slot_tracks) {
                objects_constants.push((kp_type, vec![(kp_key_k, E::Unsigned(u32::from(track.key)))]));
                for (frame, value, interp) in self.m().each(&track.frames) {
                    if push_kf(&mut objects_constants, *frame, value, interp, &interps).is_err() {
                        return Err(self.fault("an exit animation that keys a property that is no number, color or word"));
                    }
                }
            }
            for htrack in self.m().each(slot_haptics) {
                objects_constants.push((kp_type, vec![(kp_key_k, E::Unsigned(0))]));
                for beat in self.m().each(&htrack.beats) {
                    objects_constants.push((
                        primer_plan::KEYFRAME_HAPTIC_TYPE_KEY,
                        vec![
                            (kf_frame_k, E::Unsigned(beat.frame)),
                            (primer_plan::KEYFRAME_HAPTIC_DURATION_MS_KEY, E::Unsigned(beat.duration_ms)),
                            (primer_plan::KEYFRAME_HAPTIC_INTENSITY_KEY, E::Number(beat.intensity)),
                        ],
                    ));
                }
            }
        }

        let objects: Vec<ExitObject> = objects_constants
            .into_iter() // unmetered: each object charged above
            .map(|(kind, constants)| ExitObject { kind, constants })
            .collect();
        self.b.exit_animation(root_element, definition, objects, targets);
        Ok(())
    }
}

/// Give each `box-shadow: none` frame the RGB of its nearest colored shadow
/// neighbor at alpha 0 in two linear passes (`O(N)`, metered), so fading
/// preserves its hue instead of darkening through black.
fn recolor_none_shadows(meter: &Meter, values: &mut [(f32, V, Curve)], shadow_none: &[bool]) {
    let len = shadow_none.len();
    if len == 0 || !meter.each(shadow_none).any(|&is_none| is_none) {
        return;
    }
    if !meter.charge(len.saturating_mul(2)) {
        return;
    }
    let mut prev_colored: Vec<Option<usize>> = vec![None; len]; // unmetered: charged above
    let mut next_colored: Vec<Option<usize>> = vec![None; len]; // unmetered: charged above
    let mut last: Option<usize> = None;
    for (i, &is_none) in meter.each(shadow_none.iter().enumerate()) {
        if !is_none {
            last = Some(i);
        } else if let Some(slot) = prev_colored.get_mut(i) {
            *slot = last;
        }
    }
    let mut next: Option<usize> = None;
    for (i, &is_none) in meter.each(shadow_none.iter().enumerate().rev()) {
        if !is_none {
            next = Some(i);
        } else if let Some(slot) = next_colored.get_mut(i) {
            *slot = next;
        }
    }
    let mut recolored: Vec<(usize, u32)> = Vec::new();
    for i in meter.each(0..len) {
        if shadow_none.get(i) != Some(&true) {
            continue;
        }
        let neighbor = match (prev_colored.get(i).copied().flatten(), next_colored.get(i).copied().flatten()) {
            (Some(j), Some(k)) => if i - j <= k - i { Some(j) } else { Some(k) },
            (Some(j), None) => Some(j),
            (None, Some(k)) => Some(k),
            (None, None) => None,
        };
        if let Some((_, V::Color(argb), _)) = neighbor.and_then(|idx| values.get(idx)) {
            recolored.push((i, *argb & 0x00ff_ffff));
        }
    }
    for (i, transparent) in meter.each(recolored) {
        if let Some(slot) = values.get_mut(i) {
            slot.1 = V::Color(transparent);
        }
    }
}

fn lerp_channel(a: u32, b: u32, mix: f64) -> u32 {
    (f64::from(a) * (1.0 - mix) + f64::from(b) * mix).clamp(0.0, 255.0).round() as u32
}

fn lerp_color(from: u32, to: u32, mix: f64) -> u32 {
    let a = lerp_channel((from >> 24) & 0xff, (to >> 24) & 0xff, mix);
    let r = lerp_channel((from >> 16) & 0xff, (to >> 16) & 0xff, mix);
    let g = lerp_channel((from >> 8) & 0xff, (to >> 8) & 0xff, mix);
    let b = lerp_channel(from & 0xff, to & 0xff, mix);
    (a << 24) | (r << 16) | (g << 8) | b
}

struct ResolvedTrack {
    element: primer_plan::ElementId,
    position: u32,
    key: u16,
    frames: Vec<(u32, V, KeyFrameInterpolation)>,
}

struct ResolvedHapticBeat {
    frame: u32,
    duration_ms: u32,
    intensity: f32,
}

struct ResolvedHapticTrack {
    element: primer_plan::ElementId,
    position: u32,
    beats: Vec<ResolvedHapticBeat>,
}

fn is_whole_frame(v: f64) -> bool {
    v.is_finite() && (v - v.round()).abs() < 1e-6
}

/// Append `(frame, value, interp)` to a strictly-increasing `u32` frame track,
/// coalescing multiple keys that round to the same integer frame onto that
/// instant without shifting later keys forward.
fn push_quantized_frame(
    frames: &mut Vec<(u32, V, KeyFrameInterpolation)>,
    frame: u32,
    value: V,
    interp: KeyFrameInterpolation,
) {
    match frames.last_mut() {
        Some(last) if last.0 == frame => *last = (frame, value, interp),
        _ => frames.push((frame, value, interp)),
    }
}

fn push_quantized_haptic_beat(
    beats: &mut Vec<ResolvedHapticBeat>,
    frame: u32,
    duration_ms: u32,
    intensity: f32,
) {
    let next = ResolvedHapticBeat { frame, duration_ms, intensity };
    match beats.last_mut() {
        Some(last) if last.frame == frame => *last = next,
        _ => beats.push(next),
    }
}

/// Resolve one or more exit motions onto either the single motion's authored
/// `(fps, speed, quantize)` timeline or a unified 1000-fps millisecond
/// timeline. A single motion stays on its native FPS only when its delay,
/// duration, work area, and every (trimmed) keyframe land on exact integer
/// authored frames (or it is already 1000 fps at speed 1.0). Sub-frame delays,
/// fractional split times (such as `slice_color_cubic` crossings on a low-FPS
/// exit), fractional work areas, or multiple exit motions in the same arm lower
/// onto 1000 fps, trimming work areas and baking `quantize=true` steps.
#[allow(clippy::type_complexity)]
fn resolve_exit_group(
    meter: &Meter,
    group: &[(primer_plan::ElementId, &MadeExitMotion, Vec<(primer_plan::ElementId, &MadeExitTrack)>)],
) -> (u32, u32, f32, Option<(u32, u32)>, bool, Vec<ResolvedTrack>, Vec<ResolvedHapticTrack>) {
    let mut pre_trimmed: Option<Vec<Vec<(f32, V, KeyFrameInterpolation)>>> = None;

    if let [(owner_el, motion, tracks)] = group {
        let native_delay: Option<u32> = if motion.delay <= 0.0 {
            Some(0)
        } else {
            let exact = f64::from(motion.delay) * f64::from(motion.fps) * f64::from(motion.speed) / 1000.0;
            if is_whole_frame(exact) {
                Some(exact.round().clamp(0.0, f64::from(u32::MAX / 2)) as u32)
            } else {
                None
            }
        };
        if let Some(delay_frames) = native_delay {
            let already_ms = (f64::from(motion.fps) - 1000.0).abs() < 1e-6 && (f64::from(motion.speed) - 1.0).abs() < 1e-6;
            let fps = f64::from(motion.fps).round().clamp(1.0, f64::from(u32::MAX)) as u32;
            let (duration, work, trim_window): (u32, Option<(u32, u32)>, Option<(f64, f64)>) = match (motion.work, delay_frames > 0) {
                // Delayed exit with a work area: trim tracks to `[ws, we]`
                // and rebase to `0` before shifting by `delay_frames` so no
                // pre-`work-start` key collides with frame 0's delay Hold.
                (Some((ws, we)), true) => {
                    let span = (f64::from(we) - f64::from(ws)).max(0.0);
                    let dur = (span.round().clamp(1.0, f64::from(u32::MAX / 2)) as u32).saturating_add(delay_frames);
                    (dur, None, Some((f64::from(ws), f64::from(we))))
                }
                (Some((ws, we)), false) => {
                    let dur = f64::from(motion.duration).round().clamp(1.0, f64::from(u32::MAX / 2)) as u32;
                    let ws_u = f64::from(ws).round().clamp(0.0, f64::from(u32::MAX / 2)) as u32;
                    let we_u = f64::from(we).round().clamp(0.0, f64::from(u32::MAX / 2)) as u32;
                    (dur, Some((ws_u, we_u)), None)
                }
                (None, _) => {
                    let dur = (f64::from(motion.duration).round().clamp(1.0, f64::from(u32::MAX / 2)) as u32).saturating_add(delay_frames);
                    (dur, None, None)
                }
            };
            let can_stay_native = if let Some((ws, we)) = trim_window {
                let mut trimmed_list = Vec::with_capacity(tracks.len());
                let mut all_whole = already_ms || is_whole_frame(we - ws);
                for &(_, track) in meter.each(tracks) {
                    let trimmed = trim_track(meter, &track.keys, ws, we);
                    if meter.out() {
                        return (fps, duration, motion.speed, work, motion.quantize, Vec::new(), Vec::new());
                    }
                    if all_whole && !already_ms {
                        for (at, _, _) in meter.each(&trimmed) {
                            if !is_whole_frame(f64::from(*at) - ws) {
                                all_whole = false;
                                break;
                            }
                        }
                    }
                    trimmed_list.push(trimmed);
                }
                if all_whole && !already_ms {
                    for beat in meter.each(&motion.haptics) {
                        let f = f64::from(beat.frame);
                        if f >= ws - 1e-4 && f <= we + 1e-4 && !is_whole_frame(f - ws) {
                            all_whole = false;
                            break;
                        }
                    }
                }
                pre_trimmed = Some(trimmed_list);
                all_whole
            } else if already_ms {
                true
            } else {
                let mut all_whole = is_whole_frame(f64::from(motion.duration))
                    && motion.work.is_none_or(|(ws, we)| is_whole_frame(f64::from(ws)) && is_whole_frame(f64::from(we)));
                if all_whole {
                    for &(_, track) in meter.each(tracks) {
                        for (at, _, _) in meter.each(&track.keys) {
                            if !is_whole_frame(f64::from(*at)) {
                                all_whole = false;
                                break;
                            }
                        }
                        if !all_whole {
                            break;
                        }
                    }
                }
                if all_whole {
                    for beat in meter.each(&motion.haptics) {
                        if !is_whole_frame(f64::from(beat.frame)) {
                            all_whole = false;
                            break;
                        }
                    }
                }
                all_whole
            };

            if can_stay_native {
                let mut resolved = Vec::new();
                if let (Some((ws, _)), Some(trimmed_list)) = (trim_window, pre_trimmed.take()) {
                    for (&(element, track), trimmed) in meter.each(tracks.iter().zip(trimmed_list)) {
                        let mut frames: Vec<(u32, V, KeyFrameInterpolation)> = Vec::new();
                        for (at, value, interp) in meter.each(trimmed) {
                            let frame = ((f64::from(at) - ws).max(0.0).round().clamp(0.0, f64::from(u32::MAX / 2)) as u32).saturating_add(delay_frames);
                            push_quantized_frame(&mut frames, frame, value, interp);
                        }
                        if delay_frames > 0
                            && let Some(hold_val) = track.resting.as_ref()
                            && frames.first().is_some_and(|(first, _, _)| *first > 0)
                        {
                            frames.insert(0, (0, hold_val.clone(), KeyFrameInterpolation::Hold));
                        }
                        if !frames.is_empty() {
                            resolved.push(ResolvedTrack { element, position: track.position, key: track.key, frames });
                        }
                    }
                } else {
                    for &(element, track) in meter.each(tracks) {
                        let mut frames: Vec<(u32, V, KeyFrameInterpolation)> = Vec::new();
                        for (at, value, interp) in meter.each(&track.keys) {
                            let frame = (f64::from(*at).round().clamp(0.0, f64::from(u32::MAX / 2)) as u32).saturating_add(delay_frames);
                            push_quantized_frame(&mut frames, frame, value.clone(), interp.clone());
                        }
                        if delay_frames > 0
                            && let Some(hold_val) = track.resting.as_ref()
                            && frames.first().is_some_and(|(first, _, _)| *first > 0)
                        {
                            frames.insert(0, (0, hold_val.clone(), KeyFrameInterpolation::Hold));
                        }
                        if !frames.is_empty() {
                            resolved.push(ResolvedTrack { element, position: track.position, key: track.key, frames });
                        }
                    }
                }
                let mut resolved_haptics = Vec::new();
                if !motion.haptics.is_empty()
                    && let Some(position) = motion.haptic_owner_position
                {
                    let mut beats: Vec<ResolvedHapticBeat> = Vec::new();
                    if let Some((ws, we)) = trim_window {
                        for beat in meter.each(&motion.haptics) {
                            let f = f64::from(beat.frame);
                            if f >= ws - 1e-4 && f <= we + 1e-4 {
                                let frame = ((f - ws).max(0.0).round().clamp(0.0, f64::from(u32::MAX / 2)) as u32).saturating_add(delay_frames);
                                push_quantized_haptic_beat(&mut beats, frame, beat.duration_ms, beat.intensity);
                            }
                        }
                    } else {
                        for beat in meter.each(&motion.haptics) {
                            let frame = (f64::from(beat.frame).round().clamp(0.0, f64::from(u32::MAX / 2)) as u32).saturating_add(delay_frames);
                            push_quantized_haptic_beat(&mut beats, frame, beat.duration_ms, beat.intensity);
                        }
                    }
                    if !beats.is_empty() {
                        resolved_haptics.push(ResolvedHapticTrack { element: *owner_el, position, beats });
                    }
                }
                return (fps, duration, motion.speed, work, motion.quantize, resolved, resolved_haptics);
            }
        }
    }

    let mut max_end_ms: f64 = 1.0;
    let mut resolved = Vec::new();
    let mut resolved_haptics = Vec::new();
    let mut reused = pre_trimmed.take().map(Vec::into_iter);
    for (owner_el, motion, tracks) in meter.each(group) {
        let m_fps = f64::from(motion.fps.max(1.0));
        let m_speed = if motion.speed.is_finite() && motion.speed > 0.0 { f64::from(motion.speed) } else { 1.0 };
        let scale_ms = 1000.0 / m_fps / m_speed;
        let delay_ms = f64::from(motion.delay).max(0.0);
        let delay_ms_u32 = delay_ms.round().clamp(0.0, f64::from(u32::MAX / 2)) as u32;
        let (ws, we) = match motion.work {
            Some((ws, we)) => (f64::from(ws), f64::from(we)),
            None => (0.0, f64::from(motion.duration).max(0.0)),
        };
        let span_ms = (we - ws).max(0.0) * scale_ms;
        max_end_ms = max_end_ms.max(delay_ms + span_ms);
        for &(element, track) in meter.each(tracks) {
            let pre = reused.as_mut().and_then(Iterator::next);
            let mut frames = if motion.quantize {
                bake_quantized(meter, &track.keys, ws, we, scale_ms, delay_ms)
            } else if motion.work.is_some() {
                let trimmed = pre.unwrap_or_else(|| trim_track(meter, &track.keys, ws, we));
                let mut shifted: Vec<(u32, V, KeyFrameInterpolation)> = Vec::new();
                for (at, value, interp) in meter.each(trimmed) {
                    let frame = (delay_ms + (f64::from(at) - ws).max(0.0) * scale_ms).round().clamp(0.0, f64::from(u32::MAX / 2)) as u32;
                    push_quantized_frame(&mut shifted, frame, value, interp);
                }
                shifted
            } else {
                let mut shifted: Vec<(u32, V, KeyFrameInterpolation)> = Vec::new();
                for (at, value, interp) in meter.each(&track.keys) {
                    let frame = (delay_ms + f64::from(*at) * scale_ms).round().clamp(0.0, f64::from(u32::MAX / 2)) as u32;
                    push_quantized_frame(&mut shifted, frame, value.clone(), interp.clone());
                }
                shifted
            };
            if meter.out() {
                return (1000, 1, 1.0, None, false, Vec::new(), Vec::new());
            }
            if delay_ms_u32 > 0
                && let Some(hold_val) = track.resting.as_ref()
                && frames.first().is_some_and(|(first, _, _)| *first > 0)
            {
                frames.insert(0, (0, hold_val.clone(), KeyFrameInterpolation::Hold));
            }
            if !frames.is_empty() {
                resolved.push(ResolvedTrack { element, position: track.position, key: track.key, frames });
            }
        }
        if !motion.haptics.is_empty()
            && let Some(position) = motion.haptic_owner_position
        {
            let mut beats: Vec<ResolvedHapticBeat> = Vec::new();
            for beat in meter.each(&motion.haptics) {
                let f = f64::from(beat.frame);
                if f >= ws - 1e-4 && f <= we + 1e-4 {
                    let frame = (delay_ms + (f - ws).max(0.0) * scale_ms).round().clamp(0.0, f64::from(u32::MAX / 2)) as u32;
                    push_quantized_haptic_beat(&mut beats, frame, beat.duration_ms, beat.intensity);
                }
            }
            if meter.out() {
                return (1000, 1, 1.0, None, false, Vec::new(), Vec::new());
            }
            if !beats.is_empty() {
                resolved_haptics.push(ResolvedHapticTrack { element: *owner_el, position, beats });
            }
        }
    }
    let duration = max_end_ms.round().clamp(1.0, f64::from(u32::MAX / 2)) as u32;
    (1000, duration, 1.0, None, false, resolved, resolved_haptics)
}

/// Evaluate one keyframe segment `(t0, v0, interp) -> (t1, v1)` at frame `t`.
fn eval_segment(t0: f64, v0: &V, interp: &KeyFrameInterpolation, t1: f64, v1: &V, t: f64) -> V {
    if t <= t0 || t1 <= t0 {
        return v0.clone();
    }
    if t >= t1 {
        return v1.clone();
    }
    let factor = (t - t0) / (t1 - t0);
    match (v0, v1, interp) {
        (V::Uint(_), _, _) | (_, _, KeyFrameInterpolation::Hold) => v0.clone(),
        (V::Double(a), V::Double(b), KeyFrameInterpolation::CubicValue { x1, y1, x2, y2 }) => {
            let u = bound::along(f64::from(*x1), f64::from(*x2), factor);
            let val = bound::cubic([f64::from(*a), f64::from(*y1), f64::from(*y2), f64::from(*b)], u);
            V::Double(bound::stored(val))
        }
        (V::Double(a), V::Double(b), KeyFrameInterpolation::Cubic { x1, y1, x2, y2 }) => {
            let u = bound::along(f64::from(*x1), f64::from(*x2), factor);
            let eased = bound::cubic([0.0, f64::from(*y1), f64::from(*y2), 1.0], u);
            let val = f64::from(*a) + (f64::from(*b) - f64::from(*a)) * eased;
            V::Double(bound::stored(val))
        }
        (V::Double(a), V::Double(b), _) => {
            let val = f64::from(*a) + (f64::from(*b) - f64::from(*a)) * factor;
            V::Double(bound::stored(val))
        }
        (V::Color(a), V::Color(b), KeyFrameInterpolation::Cubic { x1, y1, x2, y2 }) => {
            let u = bound::along(f64::from(*x1), f64::from(*x2), factor);
            let eased = bound::cubic([0.0, f64::from(*y1), f64::from(*y2), 1.0], u);
            V::Color(lerp_color(*a, *b, eased))
        }
        (V::Color(a), V::Color(b), _) => V::Color(lerp_color(*a, *b, factor)),
        _ => v0.clone(),
    }
}

/// Evaluate a sorted keyframe track at frame `t`, clamping outside its range.
fn eval_track(meter: &Meter, keys: &[(f32, V, KeyFrameInterpolation)], t: f64) -> V {
    let Some((first_t, first_v, _)) = keys.first() else {
        return V::Double(0.0);
    };
    if t <= f64::from(*first_t) || keys.len() == 1 {
        return first_v.clone();
    }
    for i in meter.each(0..keys.len().saturating_sub(1)) {
        let (t0, ref v0, ref interp) = keys[i];
        let (t1, ref v1, _) = keys[i + 1];
        if t <= f64::from(t1) {
            return eval_segment(f64::from(t0), v0, interp, f64::from(t1), v1, t);
        }
    }
    keys.last().map_or_else(|| first_v.clone(), |(_, v, _)| v.clone())
}

/// Slice a `V::Color` cubic segment `(t0, c0, Cubic) -> (t1, c1)` onto `[a, b]`
/// (`t0 <= a < b <= t1`), splitting at interior turns and at any ARGB channel
/// `[0, 255]` saturation crossings so every sub-segment is monotonic and
/// unclipped (or a constant `Hold` while saturated).
#[allow(clippy::too_many_arguments)]
fn slice_color_cubic(
    meter: &Meter,
    t0: f64,
    c0: u32,
    [x1, y1, x2, y2]: [f64; 4],
    t1: f64,
    c1: u32,
    a: f64,
    b: f64,
) -> Vec<(f32, V, KeyFrameInterpolation)> {
    let span_t = t1 - t0;
    let fa = ((a - t0) / span_t).clamp(0.0, 1.0);
    let fb = ((b - t0) / span_t).clamp(0.0, 1.0);
    let u_a = bound::along(x1, x2, fa);
    let u_b = bound::along(x1, x2, fb);
    let x_pts = [0.0, x1, x2, 1.0];
    let y_pts = [0.0, y1, y2, 1.0];
    if u_b <= u_a {
        let c_start = lerp_color(c0, c1, bound::cubic(y_pts, u_a));
        return vec![(a as f32, V::Color(c_start), KeyFrameInterpolation::Hold)];
    }
    let mut mono = Vec::with_capacity(4);
    mono.push(u_a);
    for turn in meter.each(bound::turns(y1, y2)) {
        if turn > u_a + 1e-9 && turn < u_b - 1e-9 {
            mono.push(turn);
        }
    }
    mono.push(u_b);
    let mut thresholds: Vec<f64> = Vec::with_capacity(8);
    for shift in meter.each([24u32, 16, 8, 0]) {
        let ch0 = f64::from((c0 >> shift) & 0xff);
        let ch1 = f64::from((c1 >> shift) & 0xff);
        let diff = ch1 - ch0;
        if diff != 0.0 {
            for cand in meter.each([-ch0 / diff, (255.0 - ch0) / diff]) {
                if !thresholds.iter().any(|existing| (*existing - cand).abs() < 1e-9) { // unmetered: at most 8 channel bounds
                    thresholds.push(cand);
                }
            }
        }
    }
    let y_of = |u: f64| bound::cubic(y_pts, u);
    let mut raw_cuts = mono.clone(); // unmetered: at most 4 points
    for thresh in meter.each(thresholds) {
        for pair in meter.each(mono.windows(2)) {
            if let Some(cross) = bound::crossing(&y_of, thresh, pair[0], pair[1])
                && cross > u_a + 1e-9
                && cross < u_b - 1e-9
            {
                raw_cuts.push(cross);
            }
        }
    }
    raw_cuts.sort_by(f64::total_cmp); // unmetered: at most 28 points
    let mut cuts: Vec<f64> = Vec::with_capacity(raw_cuts.len() + 2);
    cuts.push(u_a);
    for u in meter.each(raw_cuts) {
        if u > u_a + 1e-9 && u < u_b - 1e-9 && cuts.last().is_none_or(|prev| u - *prev > 1e-9) {
            cuts.push(u);
        }
    }
    cuts.push(u_b);
    let mut out: Vec<(f32, V, KeyFrameInterpolation)> = Vec::new();
    for (idx, pair) in meter.each(cuts.windows(2).enumerate()) {
        let (u0, u1) = (pair[0], pair[1]);
        let t_start = if idx == 0 { a } else { t0 + span_t * bound::cubic(x_pts, u0) };
        let span = bound::part(x_pts, u0, u1);
        let yp = bound::part(y_pts, u0, u1);
        let c_start = lerp_color(c0, c1, yp[0]);
        let c_end = lerp_color(c0, c1, yp[3]);
        let seg = if c_start == c_end {
            KeyFrameInterpolation::Hold
        } else {
            let length = span[3] - span[0];
            let dy = yp[3] - yp[0];
            if length > 0.0 && dy.abs() > 1e-6 {
                let (nx1, nx2) = bound::forward((span[1] - span[0]) / length, (span[2] - span[0]) / length);
                KeyFrameInterpolation::Cubic {
                    x1: nx1,
                    y1: bound::stored((yp[1] - yp[0]) / dy),
                    x2: nx2,
                    y2: bound::stored((yp[2] - yp[0]) / dy),
                }
            } else {
                KeyFrameInterpolation::Linear
            }
        };
        if seg == KeyFrameInterpolation::Hold
            && out.last().is_some_and(|(_, val, prev_interp)| *val == V::Color(c_start) && *prev_interp == KeyFrameInterpolation::Hold)
        {
            continue;
        }
        out.push((t_start as f32, V::Color(c_start), seg));
    }
    if out.is_empty() {
        let c_start = lerp_color(c0, c1, bound::cubic(y_pts, u_a));
        out.push((a as f32, V::Color(c_start), KeyFrameInterpolation::Hold));
    }
    out
}

/// Slice segment `(t0, v0, interp) -> (t1, v1)` onto sub-interval `[a, b]`
/// (`t0 <= a < b <= t1`), returning the keyframe pieces covering `[a, b)`.
/// Cubic curves cut mid-segment are split with de Casteljau so easing stays exact.
#[allow(clippy::too_many_arguments)]
fn slice_segment(
    meter: &Meter,
    t0: f64,
    v0: &V,
    interp: &KeyFrameInterpolation,
    t1: f64,
    v1: &V,
    a: f64,
    b: f64,
) -> Vec<(f32, V, KeyFrameInterpolation)> {
    if (a - t0).abs() < 1e-9 && (b - t1).abs() < 1e-9 {
        return vec![(a as f32, v0.clone(), interp.clone())];
    }
    let span_t = t1 - t0;
    if span_t <= 0.0 {
        return vec![(a as f32, v0.clone(), KeyFrameInterpolation::Hold)];
    }
    let fa = ((a - t0) / span_t).clamp(0.0, 1.0);
    let fb = ((b - t0) / span_t).clamp(0.0, 1.0);
    match (v0, v1, interp) {
        (V::Uint(_), _, _) | (_, _, KeyFrameInterpolation::Hold) => vec![(a as f32, v0.clone(), KeyFrameInterpolation::Hold)],
        (V::Double(d0), V::Double(d1), KeyFrameInterpolation::Cubic { x1, y1, x2, y2 }) => {
            let u_a = bound::along(f64::from(*x1), f64::from(*x2), fa);
            let u_b = bound::along(f64::from(*x1), f64::from(*x2), fb);
            let span = bound::part([0.0, f64::from(*x1), f64::from(*x2), 1.0], u_a, u_b);
            let (fd0, fd1) = (f64::from(*d0), f64::from(*d1));
            let vals = [fd0, fd0 + (fd1 - fd0) * f64::from(*y1), fd0 + (fd1 - fd0) * f64::from(*y2), fd1];
            let piece = bound::part(vals, u_a, u_b);
            let length = span[3] - span[0];
            let seg = if length > 0.0 {
                let (nx1, nx2) = bound::forward((span[1] - span[0]) / length, (span[2] - span[0]) / length);
                KeyFrameInterpolation::CubicValue { x1: nx1, y1: bound::stored(piece[1]), x2: nx2, y2: bound::stored(piece[2]) }
            } else {
                KeyFrameInterpolation::Linear
            };
            vec![(a as f32, V::Double(bound::stored(piece[0])), seg)]
        }
        (V::Double(d0), V::Double(d1), KeyFrameInterpolation::CubicValue { x1, y1, x2, y2 }) => {
            let u_a = bound::along(f64::from(*x1), f64::from(*x2), fa);
            let u_b = bound::along(f64::from(*x1), f64::from(*x2), fb);
            let span = bound::part([0.0, f64::from(*x1), f64::from(*x2), 1.0], u_a, u_b);
            let vals = [f64::from(*d0), f64::from(*y1), f64::from(*y2), f64::from(*d1)];
            let piece = bound::part(vals, u_a, u_b);
            let length = span[3] - span[0];
            let seg = if length > 0.0 {
                let (nx1, nx2) = bound::forward((span[1] - span[0]) / length, (span[2] - span[0]) / length);
                KeyFrameInterpolation::CubicValue { x1: nx1, y1: bound::stored(piece[1]), x2: nx2, y2: bound::stored(piece[2]) }
            } else {
                KeyFrameInterpolation::Linear
            };
            vec![(a as f32, V::Double(bound::stored(piece[0])), seg)]
        }
        (V::Color(c0), V::Color(c1), KeyFrameInterpolation::Cubic { x1, y1, x2, y2 }) => {
            slice_color_cubic(meter, t0, *c0, [f64::from(*x1), f64::from(*y1), f64::from(*x2), f64::from(*y2)], t1, *c1, a, b)
        }
        _ => vec![(a as f32, eval_segment(t0, v0, interp, t1, v1, a), KeyFrameInterpolation::Linear)],
    }
}

/// Trim a sorted keyframe track to `[ws, we]`, sampling and splitting any
/// segment that crosses `ws` or `we` and discarding keys outside `[ws, we]`.
fn trim_track(meter: &Meter, keys: &[(f32, V, KeyFrameInterpolation)], ws: f64, we: f64) -> Vec<(f32, V, KeyFrameInterpolation)> {
    let Some((first_t, first_v, _)) = keys.first() else {
        return Vec::new();
    };
    let Some((last_t, last_v, _)) = keys.last() else {
        return Vec::new();
    };
    if ws >= we {
        return vec![(ws as f32, eval_track(meter, keys, ws), KeyFrameInterpolation::Hold)];
    }
    let (first_f, last_f) = (f64::from(*first_t), f64::from(*last_t));
    if we <= first_f {
        return vec![(ws as f32, first_v.clone(), KeyFrameInterpolation::Hold)];
    }
    if ws >= last_f {
        return vec![(ws as f32, last_v.clone(), KeyFrameInterpolation::Hold)];
    }
    let mut out: Vec<(f32, V, KeyFrameInterpolation)> = Vec::new();
    let push_key = |out: &mut Vec<(f32, V, KeyFrameInterpolation)>, at: f32, val: V, interp: KeyFrameInterpolation| {
        match out.last_mut() {
            Some(last) if last.0 == at => *last = (at, val, interp),
            _ => out.push((at, val, interp)),
        }
    };
    if ws < first_f {
        push_key(&mut out, ws as f32, first_v.clone(), KeyFrameInterpolation::Hold);
    }
    for i in meter.each(0..keys.len().saturating_sub(1)) {
        let (t0, ref v0, ref interp) = keys[i];
        let (t1, ref v1, _) = keys[i + 1];
        let (f0, f1) = (f64::from(t0), f64::from(t1));
        if f1 <= ws || f0 >= we || f1 <= f0 {
            continue;
        }
        let a = f0.max(ws);
        let b = f1.min(we);
        for (at, va, seg_interp) in meter.each(slice_segment(meter, f0, v0, interp, f1, v1, a, b)) {
            push_key(&mut out, at, va, seg_interp);
        }
    }
    if last_f < we {
        push_key(&mut out, last_f as f32, last_v.clone(), KeyFrameInterpolation::Hold);
    } else {
        let v_end = eval_track(meter, keys, we);
        push_key(&mut out, we as f32, v_end, KeyFrameInterpolation::Hold);
    }
    out
}

/// Bake a `quantize=true` track onto a 1000-fps millisecond timeline by
/// sampling one `Hold` keyframe at each authored frame step in `[ws, we]`.
fn bake_quantized(
    meter: &Meter,
    keys: &[(f32, V, KeyFrameInterpolation)],
    ws: f64,
    we: f64,
    scale_ms: f64,
    delay_ms: f64,
) -> Vec<(u32, V, KeyFrameInterpolation)> {
    let mut out: Vec<(u32, V, KeyFrameInterpolation)> = Vec::new();
    let Some((first_t, first_v, _)) = keys.first() else {
        return out;
    };
    let start_step = ws.floor().max(0.0) as u64;
    let end_step = we.floor().max(ws.floor().max(0.0)) as u64;
    let mut seg: usize = 0;
    for step in meter.each(start_step..=end_step) {
        let t = step as f64;
        while seg + 1 < keys.len() && f64::from(keys[seg + 1].0) <= t {
            if !meter.charge(1) {
                return out;
            }
            seg += 1;
        }
        let val = if t <= f64::from(*first_t) {
            first_v.clone()
        } else if seg + 1 >= keys.len() {
            keys.last().map_or_else(|| first_v.clone(), |(_, v, _)| v.clone())
        } else {
            let (t0, ref v0, ref interp) = keys[seg];
            let (t1, ref v1, _) = keys[seg + 1];
            eval_segment(f64::from(t0), v0, interp, f64::from(t1), v1, t)
        };
        let frame_ms = (delay_ms + (t - ws) * scale_ms).round().clamp(0.0, f64::from(u32::MAX / 2)) as u32;
        match out.last_mut() {
            Some(last) if last.0 == frame_ms => *last = (frame_ms, val, KeyFrameInterpolation::Hold),
            Some(last) if last.1 == val && step < end_step => {}
            _ => out.push((frame_ms, val, KeyFrameInterpolation::Hold)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recolor_none_shadows_runs_in_linear_metered_work() {
        let n = 10_000;
        let mut values: Vec<(f32, V, Curve)> = (0..n).map(|i| (i as f32, V::Color(0), Curve::Linear)).collect();
        values.push((n as f32, V::Color(0x80_112233), Curve::Linear));
        let mut shadow_none = vec![true; n];
        shadow_none.push(false);
        // Budget is linear in `n` (far below O(n^2) = 50_000_000).
        let meter = Meter::new(100_000);
        recolor_none_shadows(&meter, &mut values, &shadow_none);
        assert!(!meter.out(), "linear shadow recoloring must stay within linear budget (spent={})", meter.work().spent);
        assert_eq!(values[0].1, V::Color(0x00_112233));
        assert_eq!(values[n - 1].1, V::Color(0x00_112233));
        assert_eq!(values[n].1, V::Color(0x80_112233));

        // Nearest-neighbor tie-breaking: exact tie picks previous neighbor.
        let mut tie_vals = vec![
            (0.0, V::Color(0xff_aa0000), Curve::Linear),
            (1.0, V::Color(0), Curve::Linear),
            (2.0, V::Color(0xff_00bb00), Curve::Linear),
        ];
        let tie_meter = Meter::new(1_000);
        recolor_none_shadows(&tie_meter, &mut tie_vals, &[false, true, false]);
        assert_eq!(tie_vals[1].1, V::Color(0x00_aa0000));
    }

    #[test]
    fn trim_track_slices_linear_and_cubic_segments_exactly() {
        let meter = Meter::new(10_000);
        // Linear 0 -> 300 over 300ms trimmed to [100, 200].
        let linear = vec![
            (0.0, V::Double(0.0), KeyFrameInterpolation::Linear),
            (300.0, V::Double(300.0), KeyFrameInterpolation::Linear),
        ];
        let trimmed = trim_track(&meter, &linear, 100.0, 200.0);
        assert_eq!(trimmed.len(), 2);
        assert_eq!(trimmed[0].0, 100.0);
        assert_eq!(trimmed[0].1, V::Double(100.0));
        assert_eq!(trimmed[1].0, 200.0);
        assert_eq!(trimmed[1].1, V::Double(200.0));

        // Cubic curve sliced to [100, 200] must match original at midpoint 150.
        let cubic = vec![
            (0.0, V::Double(0.0), KeyFrameInterpolation::Cubic { x1: 0.2, y1: 0.8, x2: 0.4, y2: 1.0 }),
            (300.0, V::Double(300.0), KeyFrameInterpolation::Linear),
        ];
        let trimmed_cubic = trim_track(&meter, &cubic, 100.0, 200.0);
        let orig_mid = eval_track(&meter, &cubic, 150.0);
        let sliced_mid = eval_track(&meter, &trimmed_cubic, 150.0);
        let (V::Double(a), V::Double(b)) = (orig_mid, sliced_mid) else { panic!("expected doubles") };
        assert!((a - b).abs() < 0.05, "de Casteljau slice matches original cubic at midpoint: orig={a}, sliced={b}");
    }

    #[test]
    fn bake_quantized_steps_and_respects_work_meter() {
        let keys = vec![
            (0.0, V::Double(0.0), KeyFrameInterpolation::Linear),
            (10.0, V::Double(100.0), KeyFrameInterpolation::Linear),
        ];
        let meter = Meter::new(1_000);
        let baked = bake_quantized(&meter, &keys, 0.0, 10.0, 100.0, 40.0);
        assert!(!meter.out());
        assert_eq!(baked.len(), 11);
        assert_eq!(baked[0], (40, V::Double(0.0), KeyFrameInterpolation::Hold));
        assert_eq!(baked[1], (140, V::Double(10.0), KeyFrameInterpolation::Hold));
        assert_eq!(baked[10], (1040, V::Double(100.0), KeyFrameInterpolation::Hold));

        // Huge step range stops cleanly on budget exhaustion.
        let tight = Meter::new(50);
        let _ = bake_quantized(&tight, &keys, 0.0, 100_000.0, 1.0, 0.0);
        assert!(tight.out(), "huge quantized bake must trip work meter");
    }

    fn max_channel_diff(a: u32, b: u32) -> u32 {
        [24u32, 16, 8, 0]
            .into_iter()
            .map(|s| ((a >> s) & 0xff).abs_diff((b >> s) & 0xff))
            .max()
            .unwrap_or(0)
    }

    #[test]
    fn trim_track_overshooting_color_cubic_preserves_saturation_and_turns() {
        let meter = Meter::new(50_000);

        // 1. Codex r3 P2 exact case: black -> white over 1000ms with
        //    cubic-bezier(0.3333333, 2, 0.6666667, 2) trimmed to [100, 900].
        //    At 250ms, y(0.25) = 1.140625 > 1, so the color must stay clipped
        //    at 255 (0xffffffff), not sag to ~234.
        let overshoot = vec![
            (0.0, V::Color(0xff_000000), KeyFrameInterpolation::Cubic { x1: 0.333_333_3, y1: 2.0, x2: 0.666_666_7, y2: 2.0 }),
            (1000.0, V::Color(0xff_ffffff), KeyFrameInterpolation::Linear),
        ];
        let trimmed = trim_track(&meter, &overshoot, 100.0, 900.0);
        assert!(!meter.out());
        assert_eq!(
            eval_track(&meter, &trimmed, 250.0),
            V::Color(0xff_ffffff),
            "overshooting color cubic must hold clipped white at 250ms"
        );
        for t in (100..=900).step_by(25) {
            let (V::Color(orig), V::Color(got)) = (eval_track(&meter, &overshoot, t as f64), eval_track(&meter, &trimmed, t as f64)) else {
                panic!("expected color");
            };
            assert!(
                max_channel_diff(orig, got) <= 1,
                "overshoot mismatch at t={t}: orig={orig:#010x} got={got:#010x}"
            );
        }

        // 2. Both undershoot (y < 0) and overshoot (y > 1) on the same segment.
        let both = vec![
            (0.0, V::Color(0xff_000000), KeyFrameInterpolation::Cubic { x1: 0.333_333_3, y1: -1.5, x2: 0.666_666_7, y2: 2.5 }),
            (1000.0, V::Color(0xff_ffffff), KeyFrameInterpolation::Linear),
        ];
        let trimmed_both = trim_track(&meter, &both, 50.0, 950.0);
        assert_eq!(eval_track(&meter, &trimmed_both, 100.0), V::Color(0xff_000000), "undershoot holds black");
        assert_eq!(eval_track(&meter, &trimmed_both, 900.0), V::Color(0xff_ffffff), "overshoot holds white");
        for t in (50..=950).step_by(25) {
            let (V::Color(orig), V::Color(got)) = (eval_track(&meter, &both, t as f64), eval_track(&meter, &trimmed_both, t as f64)) else {
                panic!("expected color");
            };
            assert!(
                max_channel_diff(orig, got) <= 1,
                "under+over mismatch at t={t}: orig={orig:#010x} got={got:#010x}"
            );
        }

        // 3. Mixed-channel saturation: red clips at y = 1.0 while green keeps
        //    moving until y = 1.55.
        let mixed = vec![
            (0.0, V::Color(0xff_006400), KeyFrameInterpolation::Cubic { x1: 0.333_333_3, y1: 2.0, x2: 0.666_666_7, y2: 2.0 }),
            (1000.0, V::Color(0xff_ffc800), KeyFrameInterpolation::Linear),
        ];
        let trimmed_mixed = trim_track(&meter, &mixed, 100.0, 900.0);
        for t in (100..=900).step_by(25) {
            let (V::Color(orig), V::Color(got)) = (eval_track(&meter, &mixed, t as f64), eval_track(&meter, &trimmed_mixed, t as f64)) else {
                panic!("expected color");
            };
            assert!(
                max_channel_diff(orig, got) <= 1,
                "mixed-channel mismatch at t={t}: orig={orig:#010x} got={got:#010x}"
            );
        }

        // 4. Non-monotonic color cubic trimmed at equal-y endpoints (y(u_a) == y(0.5) == 0.5)
        //    must preserve the interior peak around t = 311ms instead of collapsing to Hold.
        let non_mono = vec![
            (0.0, V::Color(0xff_000000), KeyFrameInterpolation::Cubic { x1: 0.333_333_3, y1: 1.5, x2: 0.666_666_7, y2: -0.5 }),
            (1000.0, V::Color(0xff_ffffff), KeyFrameInterpolation::Linear),
        ];
        let y_of = |u: f64| bound::cubic([0.0, 1.5, -0.5, 1.0], u);
        let u_a = bound::crossing(&y_of, 0.5, 0.0, 0.3).expect("crossing at y = 0.5");
        let ws = u_a * 1000.0;
        let trimmed_non_mono = trim_track(&meter, &non_mono, ws, 500.0);
        let (V::Color(orig_peak), V::Color(got_peak)) =
            (eval_track(&meter, &non_mono, 311.0), eval_track(&meter, &trimmed_non_mono, 311.0))
        else {
            panic!("expected color");
        };
        assert_ne!(got_peak, 0xff_808080, "must not collapse equal-y non-monotonic cubic to Hold");
        assert!(
            max_channel_diff(orig_peak, got_peak) <= 1,
            "non-monotonic peak mismatch: orig={orig_peak:#010x} got={got_peak:#010x}"
        );
    }

    #[test]
    fn resolve_exit_group_low_fps_fractional_split_lowers_to_1000fps() {
        let meter = Meter::new(50_000);
        // Codex r4 P2 exact case: 10-fps delayed exit, black -> white at
        // 0ms/200ms (frames 0..2), work-end=100ms (frame 1), delay=100ms
        // (1 frame), cubic-bezier(0.3333333, 2, 0.6666667, 2).
        // `slice_color_cubic` splits at frame ~0.4126 (41.26ms), which on 10fps
        // would round to frame 0 and collide with the opening key.
        let track = MadeExitTrack {
            position: 0,
            key: 1,
            keys: vec![
                (0.0, V::Color(0xff_000000), KeyFrameInterpolation::Cubic { x1: 0.333_333_3, y1: 2.0, x2: 0.666_666_7, y2: 2.0 }),
                (2.0, V::Color(0xff_ffffff), KeyFrameInterpolation::Linear),
            ],
            resting: Some(V::Color(0xff_112233)),
        };
        let motion = MadeExitMotion {
            clock: 0,
            duration: 2.0,
            delay: 100.0,
            work: Some((0.0, 1.0)),
            fps: 10.0,
            speed: 1.0,
            quantize: false,
            tracks: Vec::new(),
            haptics: Vec::new(),
            haptic_owner_position: None,
        };
        let group = vec![(primer_plan::ElementId(0), &motion, vec![(primer_plan::ElementId(0), &track)])];
        let (fps, duration, speed, work, quantize, resolved, _) = resolve_exit_group(&meter, &group);
        assert!(!meter.out());
        assert_eq!(fps, 1000, "fractional trimmed split must lower onto 1000-fps ms timeline");
        assert_eq!(duration, 200, "100ms delay + 100ms work window = 200ms");
        assert_eq!(speed, 1.0);
        assert_eq!(work, None);
        assert!(!quantize);
        assert_eq!(resolved.len(), 1);
        let frames = &resolved[0].frames;
        assert_eq!(frames.len(), 4, "expected delay Hold + opening Cubic + saturation Hold + end Hold: {frames:?}");
        assert_eq!(frames[0], (0, V::Color(0xff_112233), KeyFrameInterpolation::Hold));
        assert_eq!(frames[1].0, 100, "opening transition starts at 100ms delay");
        assert_eq!(frames[1].1, V::Color(0xff_000000));
        assert!(matches!(frames[1].2, KeyFrameInterpolation::Cubic { .. }), "opening transition stays Cubic: {:?}", frames[1].2);
        assert!((141..=142).contains(&frames[2].0), "saturation Hold lands at ~141ms: {:?}", frames[2]);
        assert_eq!(frames[2].1, V::Color(0xff_ffffff));
        assert_eq!(frames[2].2, KeyFrameInterpolation::Hold);
        assert_eq!(frames[3], (200, V::Color(0xff_ffffff), KeyFrameInterpolation::Hold));

        // Verify evaluating the resolved track at 120ms produces an intermediate
        // gray (transition preserved) and at 150ms holds clipped white.
        let as_f32: Vec<(f32, V, KeyFrameInterpolation)> = frames.iter().map(|(f, v, i)| (*f as f32, v.clone(), i.clone())).collect();
        let V::Color(mid) = eval_track(&meter, &as_f32, 120.0) else { panic!("expected color") };
        let mid_r = (mid >> 16) & 0xff;
        assert!(mid_r > 50 && mid_r < 220, "120ms must be mid-fade gray, got r={mid_r} ({mid:#010x})");
        assert_eq!(eval_track(&meter, &as_f32, 150.0), V::Color(0xff_ffffff));

        // Codex r5 P2 exact case: 1000 fps at speed=10 (authored frames
        // 0, 1, 10, 1000 -> 0ms, 0.1ms, 1ms, 100ms). Sub-ms keys (0ms and
        // 0.1ms) coalesce onto frame 0 without shifting the genuine 1ms key
        // forward to frame 2.
        let fast_track = MadeExitTrack {
            position: 0,
            key: 1,
            keys: vec![
                (0.0, V::Double(0.0), KeyFrameInterpolation::Linear),
                (1.0, V::Double(10.0), KeyFrameInterpolation::Linear),
                (10.0, V::Double(50.0), KeyFrameInterpolation::Linear),
                (1000.0, V::Double(100.0), KeyFrameInterpolation::Linear),
            ],
            resting: None,
        };
        let fast_motion = MadeExitMotion {
            clock: 0,
            duration: 1000.0,
            delay: 0.0,
            work: None,
            fps: 1000.0,
            speed: 10.0,
            quantize: false,
            tracks: Vec::new(),
            haptics: Vec::new(),
            haptic_owner_position: None,
        };
        let sibling_track = MadeExitTrack {
            position: 1,
            key: 2,
            keys: vec![(0.0, V::Double(1.0), KeyFrameInterpolation::Linear), (1000.0, V::Double(0.0), KeyFrameInterpolation::Linear)],
            resting: None,
        };
        let merged = vec![
            (primer_plan::ElementId(0), &fast_motion, vec![(primer_plan::ElementId(0), &fast_track)]),
            (primer_plan::ElementId(1), &fast_motion, vec![(primer_plan::ElementId(1), &sibling_track)]),
        ];
        let (m_fps, m_dur, _, _, _, m_resolved, _) = resolve_exit_group(&meter, &merged);
        assert_eq!(m_fps, 1000);
        assert_eq!(m_dur, 100);
        let fast_frames = &m_resolved[0].frames;
        assert_eq!(
            fast_frames,
            &vec![
                (0, V::Double(10.0), KeyFrameInterpolation::Linear),
                (1, V::Double(50.0), KeyFrameInterpolation::Linear),
                (100, V::Double(100.0), KeyFrameInterpolation::Linear),
            ],
            "sub-ms coalescing at frame 0 must not drift later keys at 1ms -> 100ms"
        );

        // Normal integer-frame single 10-fps exit still stays on native 10 fps.
        let linear_track = MadeExitTrack {
            position: 0,
            key: 1,
            keys: vec![
                (0.0, V::Double(0.0), KeyFrameInterpolation::Linear),
                (2.0, V::Double(200.0), KeyFrameInterpolation::Linear),
            ],
            resting: Some(V::Double(0.0)),
        };
        let native_group = vec![(primer_plan::ElementId(0), &motion, vec![(primer_plan::ElementId(0), &linear_track)])];
        let (n_fps, n_dur, _, _, _, _, _) = resolve_exit_group(&meter, &native_group);
        assert_eq!(n_fps, 10, "whole-frame single exit stays on native authored FPS");
        assert_eq!(n_dur, 2);
    }

    #[test]
    fn resolve_exit_group_haptics_native_wholeness_trim_delay_and_1000fps_fallback() {
        let meter = Meter::new(50_000);
        // 1. Native 10-fps delayed exit with work area [1, 3], delay 100ms (1 frame),
        //    beat at frame 0 (outside work area) and beat at frame 2 (inside work area):
        //    stays native 10fps, filters out frame 0, rebases frame 2 -> (2 - 1) + 1 = 2, no frame-0 Hold.
        let native_motion = MadeExitMotion {
            clock: 0,
            duration: 4.0,
            delay: 100.0,
            work: Some((1.0, 3.0)),
            fps: 10.0,
            speed: 1.0,
            quantize: false,
            tracks: Vec::new(),
            haptics: vec![
                HapticBeat { frame: 0.0, duration_ms: 15, intensity: 0.4 },
                HapticBeat { frame: 2.0, duration_ms: 30, intensity: 0.85 },
            ],
            haptic_owner_position: Some(0),
        };
        let group = vec![(primer_plan::ElementId(3), &native_motion, Vec::new())];
        let (fps, dur, speed, work, quantize, resolved, resolved_haptics) = resolve_exit_group(&meter, &group);
        assert_eq!(fps, 10);
        assert_eq!(dur, 3);
        assert_eq!(speed, 1.0);
        assert_eq!(work, None);
        assert!(!quantize);
        assert!(resolved.is_empty());
        assert_eq!(resolved_haptics.len(), 1);
        assert_eq!(resolved_haptics[0].element, primer_plan::ElementId(3));
        assert_eq!(resolved_haptics[0].position, 0);
        assert_eq!(resolved_haptics[0].beats.len(), 1);
        assert_eq!(resolved_haptics[0].beats[0].frame, 2);
        assert_eq!(resolved_haptics[0].beats[0].duration_ms, 30);
        assert!((resolved_haptics[0].beats[0].intensity - 0.85).abs() < 1e-6);

        // 2. Fractional haptic frame (0.5 on 10fps = 50ms) fails native wholeness check
        //    and lowers cleanly to 1000-fps millisecond timeline (frame 50 + delay 100 = 150ms).
        let frac_motion = MadeExitMotion {
            clock: 1,
            duration: 2.0,
            delay: 100.0,
            work: None,
            fps: 10.0,
            speed: 1.0,
            quantize: false,
            tracks: Vec::new(),
            haptics: vec![HapticBeat { frame: 0.5, duration_ms: 25, intensity: 0.7 }],
            haptic_owner_position: Some(0),
        };
        let frac_group = vec![(primer_plan::ElementId(4), &frac_motion, Vec::new())];
        let (f_fps, f_dur, _, _, _, _, f_haptics) = resolve_exit_group(&meter, &frac_group);
        assert_eq!(f_fps, 1000, "fractional haptic frame must lower to 1000-fps");
        assert_eq!(f_dur, 300);
        assert_eq!(f_haptics.len(), 1);
        assert_eq!(f_haptics[0].beats.len(), 1);
        assert_eq!(f_haptics[0].beats[0].frame, 150);

        // 3. Coincident quantized exit haptic beats coalesce (newest wins) in both native & 1000fps paths.
        let dup_motion = MadeExitMotion {
            clock: 2,
            duration: 10.0,
            delay: 0.0,
            work: None,
            fps: 1000.0,
            speed: 1.0,
            quantize: false,
            tracks: Vec::new(),
            haptics: vec![
                HapticBeat { frame: 5.0, duration_ms: 10, intensity: 0.3 },
                HapticBeat { frame: 5.0, duration_ms: 25, intensity: 0.9 },
            ],
            haptic_owner_position: Some(0),
        };
        let dup_group = vec![(primer_plan::ElementId(5), &dup_motion, Vec::new())];
        let (_, _, _, _, _, _, d_haptics) = resolve_exit_group(&meter, &dup_group);
        assert_eq!(d_haptics.len(), 1);
        assert_eq!(d_haptics[0].beats.len(), 1, "coincident exit frames must coalesce");
        assert_eq!(d_haptics[0].beats[0].frame, 5);
        assert_eq!(d_haptics[0].beats[0].duration_ms, 25);
        assert!((d_haptics[0].beats[0].intensity - 0.9).abs() < 1e-6);
    }

    #[test]
    fn haptic_beats_charges_meter_linearly_for_large_timed_block() {
        use crate::checked::{Curve, FileId, HapticPulseDecl, HapticTrackDecl, KeyframesDecl};
        use crate::syntax::{Name, Pos, Span};

        let span = Span::new(Pos::new(1, 1), Pos::new(1, 2));
        let pulse_count = 300usize;
        let pulses: Vec<HapticPulseDecl> = (0..pulse_count)
            .map(|i| HapticPulseDecl {
                span,
                head: span,
                at: (i as f64) * 10.0,
                duration_ms: 5,
                duration_span: span,
                intensity: 0.7,
                intensity_span: None,
            })
            .collect();
        let block = KeyframesDecl {
            file: FileId(0),
            span,
            name: Name { span, text: "many_pulses".to_owned() },
            timed: true,
            frames: Vec::new(),
            headings: Vec::new(),
            haptic: Some(HapticTrackDecl {
                span,
                word: span,
                reference: None,
                pulses_file: FileId(0),
                pulses: std::sync::Arc::from(pulses),
            }),
            work_start: None,
            work_end: None,
            fps: None,
            quantize: false,
            off_frame: Vec::new(),
            quantize_alone: None,
            cue: None,
        };
        let anim = Animation {
            span,
            keyframes: 0,
            duration: 3000.0,
            stretched: false,
            curve: Curve::Linear,
            curve_written: None,
            delay: 0.0,
            delay_written: false,
            infinite: false,
            alternate: false,
            direction_written: false,
            fill_written: false,
            clock: 0,
            heading: None,
            state: None,
            follow: None,
            exit: true,
        };

        // O(N) budget (1000 << 300^2 = 90_000) succeeds with all 300 beats converted.
        let linear_meter = Meter::new(1_000);
        let beats = haptic_beats(&linear_meter, &anim, &block);
        assert!(!linear_meter.out(), "O(N) haptic_beats must not exhaust linear meter");
        assert_eq!(beats.len(), pulse_count);

        // Tight budget below pulse_count is actually charged and runs out cleanly.
        let tiny_meter = Meter::new(10);
        let partial = haptic_beats(&tiny_meter, &anim, &block);
        assert!(tiny_meter.out(), "haptic_beats must charge the meter");
        assert!(partial.len() < pulse_count);
    }
}
