#[allow(unused_imports)]
use primer_plan::property::words::{CHANGE, ITALIC, SUBMIT, VALUE};
#[allow(unused_imports)]
use crate::syntax::{Operator, Side, Unit};
#[allow(unused_imports)]
use super::super::*;
#[allow(unused_imports)]
use super::super::examples::*;

pub(crate) const ORDER: u32 = 15;

pub(crate) const WORDS: &[Word] = &[
    word(LAYER, Place::Animator, "In an `animator`, a named layer of states. It plays beside the others, so a mascot and a badge can each keep their own state.", CHEER),
    word(ENTRY, Place::Animator, "In a `layer`, the line whose `to` line names the state the layer starts in.", CHEER),
    word(ANY, Place::Animator, "In a `layer`, the line whose `to` lines can start from whatever state the layer is in.", CHEER),
    word(STATE, Place::Animator, "In a `layer`, a named state that plays a `keyframes` block with `animation=`, or nothing with none. The block names the elements it moves by `id`.", CHEER),
    word(MOVE_TO, Place::Animator, "Beneath `entry`, `any` or a state, names the state of the layer to move to: `to cheer when=bought duration=200ms`.", CHEER),
    word(ANIMATION, Place::Animator, "On a state, the block it plays and how, as an element's `animation=` is written, with no delay: `animation=\"idle infinite alternate\"`.", CHEER),
    word(MOVE_WHEN, Place::Animator, "On a `to` line, the condition over the component's props and state that starts the move: `when=bought`. With none, it starts at once.", CHEER),
    word(MOVE_DURATION, Place::Animator, "On a `to` line, how long the two states mix as the layer moves, a time: `duration=200ms`. With none, the move is instant.", CHEER),
    word(EXIT_TIME, Place::Animator, "On a `to` line, how far through the state's animation the move waits, a percent or a time: `exit-time=100%`.", CHEER),
    word(STATE_ACTION, Place::Animator, "On a state, names the action it runs each time the layer enters it: `entered=cheered`.", CHEER),
    word(HAPTIC, Place::Animator, "Inside `keyframes`, a bare `haptic` track of pulses or `haptic \"<name>\"` referencing a top-level `haptic` pattern.", HAPTICS),
    word(
        SCROLL_AXIS,
        Place::Attribute,
        "On a `scroll`, sets the scroll axis: `\"y\"` (default), `\"x\"`, or `\"both\"`.",
        MOTION_SCROLL_SNAP,
    ),
    word(
        SCROLL_SNAP,
        Place::Attribute,
        "On a `scroll`, snaps stops to pages or items: `\"none\"`, `\"page\"`, or `\"item\"`.",
        MOTION_SCROLL_SNAP,
    ),
    word(
        SCROLL_SNAP_ALIGN,
        Place::Attribute,
        "On a snapped `scroll`, aligns stops to `\"start\"` or `\"center\"`.",
        MOTION_SCROLL_SNAP,
    ),
    word(
        SCROLL_INDEX,
        Place::Attribute,
        "On a snapped `scroll`, binds the controlled 0-based stop index (`number`).",
        MOTION_SCROLL_SNAP,
    ),
    word(
        SCROLL_TO,
        Place::Attribute,
        "On a `scroll`, animates programmatically to a scroll offset in points (`number`).",
        MOTION_SCROLL_SNAP,
    ),
    word(
        SCROLL_TIMELINE,
        Place::Attribute,
        "On a `scroll`, names a timeline and axis its scroll drives, such as `scroll-timeline=\"--plans y\"`.",
        MOTION_SCROLL,
    ),
    word(
        SWIPERIGHT,
        Place::Attribute,
        "Makes an element horizontally draggable and runs an action when a swipe right lifts at or past 64 points: `swiperight=accept`.",
        MOTION_DRAG,
    ),
    word(
        SWIPELEFT,
        Place::Attribute,
        "Makes an element horizontally draggable and runs an action when a swipe left lifts at or past 64 points: `swipeleft=skip`.",
        MOTION_DRAG,
    ),
    word(
        SWIPE_MODE,
        Place::Attribute,
        "On a swipeable element, sets drag feel: `\"tug\"` (default rubber-band spring-back) or `\"throw\"` (1:1 drag with velocity fly-off).",
        MOTION_DRAG,
    ),
    word(
        SWIPE_THRESHOLD,
        Place::Attribute,
        "On a swipeable element, sets the swipe commit threshold in points (default `64`): `swipe-threshold=110`.",
        MOTION_DRAG,
    ),
    word(
        DRAG_CROSS_AXIS,
        Place::Attribute,
        "On a swipeable element, sets cross-axis tracking in `0..1` (default `0` for tug, `0.35` for throw): `drag-cross-axis=0.35`.",
        MOTION_DRAG,
    ),
    word(
        DRAG_TIMELINE,
        Place::Attribute,
        "On a swipeable element, names a drag timeline and axis (`x` or `y`), such as `-primer-drag-timeline=\"--swipe x\"`.",
        MOTION_DRAG,
    ),
    word(
        ANIMATION_TIMELINE,
        Place::Attribute,
        "Drives `animation=` from a scroll/drag (`\"--plans\"`) or route (`\"-primer-presentation\"`, `\"-primer-presentation-cover\"`).",
        MOTION_SCROLL,
    ),
    word(
        ANIMATION_RANGE,
        Place::Attribute,
        "Beside `animation-timeline`, sets the range where scroll, drag, or presentation runs the animation.",
        MOTION_SCROLL,
    ),
    word(
        EXIT_ANIMATION,
        Place::Attribute,
        "One-shot `keyframes` animation played as an element leaves an `if`, `match`, `for` or used non-route component.",
        MOTION_EXIT,
    ),
    word(
        SHARED_ELEMENT,
        Place::Attribute,
        "Declares a static or dynamic hero flight key on an element or component use: `shared-element=\"hero\"`.",
        MOVES,
    ),
    word(COLOR_SCHEME, Place::Attribute, "Fixes the scheme an element and everything in it is drawn in, `\"light\"` or `\"dark\"`, whatever the phone is set to: `color-scheme=\"dark\"`.", PLANS),
    word(STATUS_BAR, Place::Attribute, "On a component's root, sets the status bar: `\"auto\"`, `\"light-content\"`, `\"dark-content\"`, `\"hidden\"`, or a `string` expression.", SYSTEM_BARS),
    word(HOME_BAR, Place::Attribute, "On a component's root, sets the home bar: `\"auto\"`, `\"light-content\"`, `\"dark-content\"`, `\"auto-hide\"`, or a `string` expression.", SYSTEM_BARS),
    word(KEY, Place::Attribute, "On a `for`, a value read from the item that is different for every row; a row keeps its state while its key stays in the list.", ROWS),
    word(VALUE, Place::Attribute, "On an `input`, `select` or `option`, its `string` value; on a `slider`, its `number` value.", FIELD),
    word(CHANGE, Place::Attribute, "On an `input`, `toggle`, `slider`, `select` or snapped `scroll`, names the action run with its new value.", FIELD),
    word(SUBMIT, Place::Attribute, "On an `input`, names the action it runs when the person presses Return. Return then lowers the keyboard.", FIELD),
    word(PLACEHOLDER, Place::Attribute, "On an `input` or `select`, the words it shows while its value is empty or unmatched. On an `input`, color it with a `::placeholder` block.", FIELD),
    word(MAXLENGTH, Place::Attribute, "On an `input`, the most UTF-16 code units it takes (most emoji count 2), a whole number written out.", FIELD),
    word(
        TYPE,
        Place::Attribute,
        "On an `input`, the keyboard it asks for: `\"text\"`, `\"email\"`, `\"password\"`, `\"search\"`, `\"tel\"`, `\"url\"` or `\"number\"`. `\"password\"` hides the text.",
        FIELD,
    ),
    word(
        AUTOFOCUS,
        Place::Attribute,
        "On an `input`, `true` focuses the field automatically when its view presents.",
        FIELD,
    ),
    word(
        AUTOCOMPLETE,
        Place::Attribute,
        "On an `input`, the autofill hint (`\"off\"`, `\"one-time-code\"`, `\"tel\"`, `\"email\"`, `\"name\"`, `\"username\"`, `\"postal-code\"`, etc.).",
        FIELD,
    ),
    word(
        RETURN_KEY,
        Place::Attribute,
        "On an `input`, the keyboard action key (`\"default\"`, `\"done\"`, `\"next\"`, `\"go\"`, `\"search\"`, `\"send\"` or `\"continue\"`).",
        FIELD,
    ),
    word(
        PRESENTATION,
        Place::Attribute,
        "How a stack row shows: `\"push\"`, `\"sheet\"`, `\"cover\"`, `\"fade\"`, `\"none\"` or `\"custom\"`. Unwritten is a push; the first arrives as a cover.",
        MOVES,
    ),
    word(
        PRESENTATION_TIMING,
        Place::Attribute,
        "On a `\"custom\"` or `\"fade\"` row, sets enter and optional exit duration and curve or spring.",
        MOVES,
    ),
    word(
        PRESENTATIONEND,
        Place::Attribute,
        "On a `\"custom\"` or `\"fade\"` stack row, names a zero-argument root action run once after an entering presentation settles.",
        MOVES,
    ),
    word(
        DETENT,
        Place::Attribute,
        "On a sheet's row, the heights it rests at: `\"medium\"`, `\"large\"`, `\"fit-content\"`, a percent, or points; several share quotes: `\"medium large\"`.",
        SHOP,
    ),
    word(
        SWIPE,
        Place::Attribute,
        "On a `\"sheet\"`, `\"push\"`, `\"custom\"`, or `\"fade\"` row, names the control `id` a swipe presses.",
        SHOP,
    ),
    word(NONE, Place::Attribute, "`swipe=none` on a row of the stack: no swipe closes that sheet, and no edge swipe pops that pushed page.", SHOP),
];
