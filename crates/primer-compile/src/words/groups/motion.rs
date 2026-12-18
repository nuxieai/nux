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
        DRAG_TIMELINE,
        Place::Attribute,
        "On a swipeable element, names a drag timeline and axis (`x`), such as `-primer-drag-timeline=\"--swipe x\"`.",
        MOTION_DRAG,
    ),
    word(
        ANIMATION_TIMELINE,
        Place::Attribute,
        "Drives an element's `animation=` from a scroll or drag timeline in the same component: `animation-timeline=\"--plans\"`.",
        MOTION_SCROLL,
    ),
    word(
        ANIMATION_RANGE,
        Place::Attribute,
        "Beside `animation-timeline`, sets where scroll or drag runs the animation: points (`\"0 160\"`), percents (`\"0% 50%\"`) or `\"normal\"`.",
        MOTION_SCROLL,
    ),
    word(
        EXIT_ANIMATION,
        Place::Attribute,
        "One-shot `keyframes` animation played as an element leaves an `if`, `match`, `for` or used component.",
        MOTION_EXIT,
    ),
    word(COLOR_SCHEME, Place::Attribute, "Fixes the scheme an element and everything in it is drawn in, `\"light\"` or `\"dark\"`, whatever the phone is set to: `color-scheme=\"dark\"`.", PLANS),
    word(KEY, Place::Attribute, "On a `for`, a value read from the item that is different for every row; a row keeps its state while its key stays in the list.", ROWS),
    word(VALUE, Place::Attribute, "On an `input`, `select` or `option`, its `string` value; on a `slider`, its `number` value.", FIELD),
    word(CHANGE, Place::Attribute, "On an `input`, `toggle`, `slider` or `select`, names the action it runs when its value changes, with the new value as the action's last argument.", FIELD),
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
        PRESENTATION,
        Place::Attribute,
        "How a stack row shows: `\"push\"`, `\"sheet\"`, `\"cover\"`, `\"fade\"`, `\"none\"` or `\"move\"`. Unwritten is a push; the first arrives as a cover.",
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
        "On a sheet or push row, the `id` of the control a swipe presses: `swipe=\"close\"`. Where the page has none, the sheet closes or the page pops.",
        SHOP,
    ),
    word(NONE, Place::Attribute, "`swipe=none` on a row of the stack: no swipe closes that sheet, and no edge swipe pops that pushed page.", SHOP),
];
