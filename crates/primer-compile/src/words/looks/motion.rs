#[allow(unused_imports)]
use primer_plan::property::words::{CHANGE, ITALIC, SUBMIT, VALUE};
#[allow(unused_imports)]
use super::super::*;

pub(crate) const ORDER: u32 = 9;

/// `keyframes breathe`: a timeline of keys, its frames beneath it, each
/// headed by when it is and holding the values it keys.
pub const KEYFRAMES: &str = "keyframes";

/// `animation="breathe 1.6s ease-in-out infinite"`: the one animation an
/// element plays, as CSS's shorthand writes it.
pub const ANIMATION: &str = "animation";

/// `-primer-enter-animation="fade_in 200ms ease-out"`: the one-shot animation
/// an element plays automatically when mounted (allowed inside `if`/`match`/`for`).
pub const ENTER_ANIMATION: &str = "-primer-enter-animation";

/// `-primer-exit-animation="fade_out 200ms ease-in"`: the one-shot animation an
/// element plays as it leaves the view.
pub const EXIT_ANIMATION: &str = "-primer-exit-animation";

/// In a frame: the curve its keys ease along to the next frame's.
pub const TIMING_FUNCTION: &str = "animation-timing-function";

/// On a `keyframes` line: where the part of the block played starts and
/// ends, a time or a percent of the block.
pub const WORK_START: &str = "work-start";

pub const WORK_END: &str = "work-end";

/// On a `keyframes` line: its frame rate, frames a second, the engine's
/// own word.
pub const FPS: &str = "fps";

/// On a `keyframes` line: each drawing holds until the next whole frame
/// of its `fps=`, the engine's own word.
pub const QUANTIZE: &str = "quantize";

/// `animationend=reveal`: the action an element runs when the animation
/// it plays ends, named as the web names the event.
pub const ANIMATIONEND: &str = "animationend";

/// `transitionend=done`: the action an element runs when its `transition=`
/// finishes settling.
pub const TRANSITIONEND: &str = primer_plan::property::words::TRANSITIONEND;

/// `presentationend=landed`: the action run when a `custom` or `fade` presentation finishes landing.
pub const PRESENTATIONEND: &str = primer_plan::property::words::PRESENTATIONEND;

/// `presentation-timing="380ms -primer-spring(0.2)"`: enter/exit timing on `custom` or `fade` routes.
pub const PRESENTATION_TIMING: &str = primer_plan::property::words::PRESENTATION_TIMING;

/// `shared-element="hero"` or ``shared-element=`card-${item.id}` ``: dynamic shared-element flight key.
pub const SHARED_ELEMENT: &str = primer_plan::property::words::SHARED_ELEMENT;

/// `animation-timeline="-primer-presentation"`: built-in scrubbable route presentation progress timeline.
pub const PRESENTATION_TIMELINE: &str = "-primer-presentation";

/// `animation-timeline="-primer-presentation-cover"`: built-in scrubbable covered-route progress timeline
/// (`0%` uncovered at rest -> `100%` covered by an arriving `"custom"` or `"fade"` route, UNIV-8924).
pub const PRESENTATION_COVER_TIMELINE: &str = "-primer-presentation-cover";

/// In a frame: `cue="in_jar"` names that time of the block, which the
/// element that plays it hears by [`ANIMATIONCUE`]. A block holds one.
pub const CUE: &str = crate::cue_word!();

/// `animationcue=add_ten`: the action an element runs each time the
/// animation it plays reaches its block's [`CUE`], as `animationend=`
/// names the one it runs at the end.
pub const ANIMATIONCUE: &str = crate::animation_cue_word!();

/// `animator` inside a component: its one state machine, the layers
/// beneath it, each with its states and the moves between them.
pub const ANIMATOR: &str = "animator";

/// In an `animator`: `layer body`, a layer of states that plays beside
/// the others.
pub const LAYER: &str = "layer";

/// In a layer: the line whose `to` lines say the state the layer starts
/// in.
pub const ENTRY: &str = "entry";

/// In a layer: the line whose `to` lines can start from every state.
pub const ANY: &str = "any";

/// Beneath a state, `entry` or `any`: `to cheer when=bought`, a move to
/// another state of the layer.
pub const MOVE_TO: &str = "to";

/// On a `to` line: the condition, over the component's props and state,
/// that starts the move.
pub const MOVE_WHEN: &str = "when";

/// On a `to` line: how long the two states mix, a time.
pub const MOVE_DURATION: &str = "duration";

/// On a `to` line: how far through the state's animation the move waits
/// for, a percent or a time.
pub const EXIT_TIME: &str = "exit-time";

/// On a state's line: the action that runs each time the state starts.
/// Decided by Levi; a state's end will take `exited=` (UNIV-7947).
pub const STATE_ACTION: &str = "entered";

/// In an `animator`: declares a named trigger input (`trigger celebrate`).
pub const TRIGGER: &str = "trigger";

/// In an action: fires an `animator` trigger (`fire celebrate`).
pub const FIRE: &str = "fire";

/// In an action (`haptic "selection" [intensity=0.8]`), inside `keyframes`
/// (`haptic` sensory track heading), and in tests (`expect haptic "..."`).
pub const HAPTIC: &str = "haptic";

/// Optional amplitude (`0..=1`) on `haptic` action statements, `keyframes`
/// `haptic` pulse lines, and `expect haptic` test steps.
pub const INTENSITY: &str = "intensity";

/// The 11 built-in semantic haptic preset names supported in Phase 1.
pub const HAPTIC_PRESETS: [&str; 11] = [
    "selection",
    "light",
    "medium",
    "heavy",
    "soft",
    "rigid",
    "success",
    "warning",
    "error",
    "nudge",
    "buzz",
];

/// On a `to` line: fires the move when a named trigger fires (`on=celebrate`).
pub const MOVE_ON: &str = "on";

/// On a `state` line: playback speed multiplier (`speed=1.5`).
pub const SPEED: &str = "speed";

/// On a `state`, `entry`, or `any` line: picks randomly among valid `to` moves.
pub const RANDOM: &str = "random";

/// On a `state`, `entry`, or `any` line: resets the state on re-entry.
pub const RESET: &str = "reset";

/// On a `to` line: relative weight for random transition selection (`weight=3`).
pub const WEIGHT: &str = "weight";

/// In a `layer`: declares a 1D blend state (`blend mood by=score`).
pub const BLEND: &str = "blend";

/// In a `layer`: declares a direct-mix state (`mix face`), or on a `layer` line
/// sets the layer's blend mix (`layer overlay mix=amount`).
pub const MIX: &str = "mix";

/// On a `layer` line: additive blend mode (`additive=true`).
pub const ADDITIVE: &str = "additive";

/// On a `scroll`: which axis/axes scroll (`"y"`, `"x"`, or `"both"`).
pub const SCROLL_AXIS: &str = "axis";

/// On a `scroll`: snap mode (`"none"`, `"page"`, or `"item"`).
pub const SCROLL_SNAP: &str = primer_plan::property::words::SCROLL_SNAP;

/// On a snapped `scroll`: stop alignment (`"start"` or `"center"`).
pub const SCROLL_SNAP_ALIGN: &str = primer_plan::property::words::SCROLL_SNAP_ALIGN;

/// On a snapped `scroll`: controlled 0-based snap index expression.
pub const SCROLL_INDEX: &str = primer_plan::property::words::SCROLL_INDEX;

/// On a `scroll`: programmatic scroll offset expression in points.
pub const SCROLL_TO: &str = primer_plan::property::words::SCROLL_TO;

/// `scroll-timeline="--plans y"`: on a `scroll`, names a timeline and
/// axis that other animations in the same component can follow.
pub const SCROLL_TIMELINE: &str = "scroll-timeline";

/// `swiperight=accept`: on an element, makes it horizontally draggable and
/// names the action run when a swipe right lifts at or past 64 points.
pub const SWIPERIGHT: &str = primer_plan::property::words::SWIPERIGHT;

/// `swipeleft=skip`: on an element, makes it horizontally draggable and
/// names the action run when a swipe left lifts at or past 64 points.
pub const SWIPELEFT: &str = primer_plan::property::words::SWIPELEFT;

/// `swipeup=dismiss`: on an element, makes it vertically draggable and
/// names the action run when a swipe up lifts at or past 64 points.
pub const SWIPEUP: &str = primer_plan::property::words::SWIPEUP;

/// `swipedown=refresh`: on an element, makes it vertically draggable and
/// names the action run when a swipe down lifts at or past 64 points.
pub const SWIPEDOWN: &str = primer_plan::property::words::SWIPEDOWN;

/// `swipe-mode="throw"`: on a swipeable element, sets drag behavior to `"tug"`
/// (default rubber-band past threshold, spring back on lift) or `"throw"`
/// (1:1 unbounded drag with velocity-continued fly-off on commit).
pub const SWIPE_MODE: &str = "swipe-mode";

/// `swipe-threshold=110`: on a swipeable element, sets the swipe commit
/// distance in points (default `64`).
pub const SWIPE_THRESHOLD: &str = "swipe-threshold";

/// `drag-cross-axis=0.35`: on a swipeable element, sets cross-axis finger
/// tracking freedom in `0..=1` (default `0` for `"tug"`, `0.35` for `"throw"`).
pub const DRAG_CROSS_AXIS: &str = "drag-cross-axis";

/// `-primer-drag-timeline="--swipe x"`: on an element with `swiperight=` or
/// `swipeleft=`, names a drag timeline and axis (`x` or `y`) that other
/// animations in the same component can follow.
pub const DRAG_TIMELINE: &str = "-primer-drag-timeline";

/// `animation-timeline="--plans"`: drives an element's `animation=` from
/// a `scroll`'s `scroll-timeline` or a swipeable element's
/// `-primer-drag-timeline` in the same component.
pub const ANIMATION_TIMELINE: &str = "animation-timeline";

/// `animation-range="0 160"`: beside `animation-timeline`, sets the
/// scroll or drag range over which the animation runs, in points, percents
/// or `"normal"`.
pub const ANIMATION_RANGE: &str = "animation-range";

/// In `animation=`: plays it again forever.
pub const INFINITE: &str = "infinite";

/// In `animation=`: every second play runs it backward.
pub const ALTERNATE: &str = "alternate";

/// In `animation=`: the direction CSS starts with, written or not.
pub(crate) const NORMAL_DIRECTION: &str = "normal";

/// The curve a key eases along when nothing names one, as CSS has it.
pub const DEFAULT_CURVE: &str = "ease";

/// The curves a key eases along, by CSS's names, and `cubic-bezier(…)`.
pub const CURVES: &[&str] = &["ease", "linear", "ease-in", "ease-out", "ease-in-out", "step-end"];

/// `cubic-bezier(0.2, 0, 0, 1)`: a curve by its two control points.
pub const CUBIC_BEZIER: &str = "cubic-bezier";

/// The units a time is written in, in `animation=` and a frame's head.
pub(crate) const MILLISECONDS: &str = "ms";

pub(crate) const SECONDS: &str = "s";

/// `transition="background-color 200ms ease-out, scale 400ms
/// -primer-spring(0.3)"`: how an element eases a change of a property it
/// binds, as CSS's shorthand writes it (UNIV-7906).
pub const TRANSITION: &str = "transition";

/// In `transition=`: every property the element binds that eases.
pub const ALL_PROPERTIES: &str = "all";

/// `-primer-spring(0.3)`, a spring that fills its duration, or
/// `-primer-spring(170, 26, 1)`, one that runs until it rests: a curve of
/// Nux's own (D 2026-12-01 22:59).
pub const SPRING: &str = "-primer-spring";

/// CSS's longhands of `transition` and its end event: Nux writes the one
/// shorthand, and has no end event of a transition.
pub(crate) const TRANSITION_LONGHANDS: &[&str] = &["transition-property", "transition-duration", "transition-timing-function", "transition-delay", "transition-behavior"];

/// What a transition of a property does while the person asks the phone
/// for reduced motion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reduced {
    /// It lands at once: the property moves or resizes the element.
    Lands,
    /// It still eases: it fades or recolors, and moves nothing.
    Eases,
}

/// The properties a transition eases, each with what it does under
/// reduced motion: the one table that says which (beside the 11-30 fade
/// rulings, D:1331 and D:1541). A property that moves or resizes the
/// element lands at once; opacity, colors and corners still ease.
pub const EASED: &[(&str, Reduced)] = &[
    ("opacity", Reduced::Eases),
    ("background-color", Reduced::Eases),
    (FILTER, Reduced::Eases),
    (BACKDROP_FILTER, Reduced::Eases),
    ("border-color", Reduced::Eases),
    ("border-top-color", Reduced::Eases),
    ("border-right-color", Reduced::Eases),
    ("border-bottom-color", Reduced::Eases),
    ("border-left-color", Reduced::Eases),
    ("color", Reduced::Eases),
    ("border-radius", Reduced::Eases),
    ("border-top-left-radius", Reduced::Eases),
    ("border-top-right-radius", Reduced::Eases),
    ("border-bottom-right-radius", Reduced::Eases),
    ("border-bottom-left-radius", Reduced::Eases),
    ("width", Reduced::Lands),
    ("height", Reduced::Lands),
    ("min-width", Reduced::Lands),
    ("min-height", Reduced::Lands),
    ("max-width", Reduced::Lands),
    ("max-height", Reduced::Lands),
    ("padding-top", Reduced::Lands),
    ("padding-right", Reduced::Lands),
    ("padding-bottom", Reduced::Lands),
    ("padding-left", Reduced::Lands),
    ("margin-top", Reduced::Lands),
    ("margin-right", Reduced::Lands),
    ("margin-bottom", Reduced::Lands),
    ("margin-left", Reduced::Lands),
    ("gap", Reduced::Lands),
    ("row-gap", Reduced::Lands),
    ("column-gap", Reduced::Lands),
    ("flex", Reduced::Lands),
    ("flex-grow", Reduced::Lands),
    ("flex-shrink", Reduced::Lands),
    ("flex-basis", Reduced::Lands),
    ("aspect-ratio", Reduced::Lands),
    ("top", Reduced::Lands),
    ("right", Reduced::Lands),
    ("bottom", Reduced::Lands),
    ("left", Reduced::Lands),
    ("z-index", Reduced::Lands),
    ("border-width", Reduced::Lands),
    ("border-top-width", Reduced::Lands),
    ("border-right-width", Reduced::Lands),
    ("border-bottom-width", Reduced::Lands),
    ("border-left-width", Reduced::Lands),
    (FONT_SIZE, Reduced::Lands),
    ("line-height", Reduced::Lands),
    ("letter-spacing", Reduced::Lands),
    (TRANSLATE, Reduced::Lands),
    (ROTATE, Reduced::Lands),
    (SCALE, Reduced::Lands),
];

/// What a transition of the property `name` does under reduced motion,
/// when a transition eases it ([`EASED`]).
pub fn eased(name: &str) -> Option<Reduced> {
    EASED.iter().find(|(property, _)| *property == name).map(|(_, reduced)| *reduced) // unmetered: a fixed table
}

/// The one longhand of the shorthand `name` whose value eases, when a
/// transition naming it eases a change of the shorthand: `flex`'s grow is
/// a number, while its shrink and basis change at once in its records.
pub fn eased_part(name: &str) -> Option<&'static str> {
    match name {
        "flex" => Some("flex-grow"),
        _ => None,
    }
}

/// The longhands a transition naming the shorthand `name` covers beside
/// the shorthand itself, as CSS Transitions 1 (2.1) has a shorthand stand
/// for each of its longhands: `flex`'s grow, shrink and basis. `padding`,
/// `margin` and `border-radius` cover their sides or corners by [`longhands`].
pub fn transition_parts(name: &str) -> &'static [&'static str] {
    match name {
        "flex" => &["flex-grow", "flex-shrink", "flex-basis"],
        _ => &[],
    }
}

/// The properties a frame keys: each lands only in records every
/// element keeps whatever value it holds, so a key moves it between two
/// values with no other record to change. Each written as in CSS, and a
/// part of a drawing's by SVG's names ([`PART_KEYED`]).
pub const KEYED: &[&str] = &[
    "opacity", "padding-top", "padding-right", "padding-bottom", "padding-left", "margin-top", "margin-right", "margin-bottom", "margin-left", "gap",
    "flex-grow", "flex-shrink", "border-width", "border-top-width", "border-right-width", "border-bottom-width", "border-left-width",
    BORDER_RADIUS, "border-top-left-radius", "border-top-right-radius", "border-bottom-right-radius", "border-bottom-left-radius",
    "background-color", BOX_SHADOW, FILTER, BACKDROP_FILTER, "border-color", "border-top-color", "border-right-color", "border-bottom-color", "border-left-color", TRANSLATE, ROTATE, SCALE,
    FONT_SIZE, "letter-spacing", TEXT_DECORATION, "fill", "stroke", "stroke-width", "stroke-dasharray", "stroke-dashoffset", "trim-start", "trim-end", "trim-offset", VISIBILITY, PATH_DATA,
];

/// The properties a frame keys on a part of a drawing alone (UNIV-7827),
/// read by SVG's grammar: its paint, which an `svg` passes to its parts
/// too ([`PART_PAINT_KEYED`]), and its moves. A part is keyed by these
/// and `opacity`, and a `path` by its [`PATH_DATA`] too.
pub const PART_KEYED: &[&str] = &["fill", "stroke", "stroke-width", "stroke-dasharray", "stroke-dashoffset", "trim-start", "trim-end", "trim-offset", ROTATE, SCALE, TRANSLATE, PATH_DATA];

/// `d="M4 12 C4 4 20 4 20 12 Z"`: a `path`'s path data, which a frame keys
/// as SVG's `d`, between paths of the same commands (UNIV-7802).
pub const PATH_DATA: &str = "d";

/// The keyed paint of a part, which an `svg` or a `g` passes down.
pub const PART_PAINT_KEYED: &[&str] = &["fill", "stroke", "stroke-width", "stroke-dasharray", "stroke-dashoffset", "trim-start", "trim-end", "trim-offset"];

/// `translate="0 24"`: where an element is drawn, moved across and then
/// down from where it is laid out, moving nothing around it.
pub const TRANSLATE: &str = "translate";

/// `rotate=-30`: how far an element is turned, about its center.
pub const ROTATE: &str = "rotate";

/// `scale=1.2`: how an element is sized, about its center, across and
/// then down.
pub const SCALE: &str = "scale";

/// The markup's words for one direction of [`TRANSLATE`], which a look
/// writes as `translate` with both.
pub(crate) const TRANSLATE_AXES: &[&str] = &["translate-x", "translate-y"];

/// What a refusal of one of [`TRANSLATE_AXES`] adds after its sentence.
pub(crate) fn translate_hint() -> String {
    format!(": an element moves with `{TRANSLATE}`, across and then down, as `{TRANSLATE}={QUOTE}0 24{QUOTE}`")
}

pub(crate) const LOOK: &[(&str, Takes)] = &[
    (TRANSLATE, Takes::Translate),
    (ROTATE, Takes::Angle),
    (SCALE, Takes::Scale),
    (TRANSITION, Takes::Transition),
];
