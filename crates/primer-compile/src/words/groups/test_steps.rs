#[allow(unused_imports)]
use primer_plan::property::words::{CHANGE, ITALIC, SUBMIT, VALUE};
#[allow(unused_imports)]
use crate::syntax::{Operator, Side, Unit};
#[allow(unused_imports)]
use super::super::*;
#[allow(unused_imports)]
use super::super::examples::*;

pub(crate) const ORDER: u32 = 18;

pub(crate) const GIVEN: &str = "given";

/// `provide drafts.read, experiments.read`: sets the capability environment in a test.
pub(crate) const PROVIDE: &str = "provide";

pub(crate) const CLOCK: &str = "clock";

pub(crate) const TO: &str = "to";

pub(crate) const TAP: &str = "tap";

/// `type "name" "ada"`: the person types into an `input`.
pub(crate) const TYPE: &str = "type";

/// The one key a `type` step presses: Return.
pub(crate) const ENTER: &str = "Enter";

pub(crate) const APP: &str = "app";

pub(crate) const CLOSES: &str = "closes";

pub(crate) const OPENS: &str = "opens";

pub(crate) const EXPECT: &str = "expect";

pub(crate) const ROUTE: &str = "route";

pub(crate) const OWED: &str = "owed";

pub(crate) const HELD: &str = "held";

pub(crate) const ENDED: &str = "ended";

/// `expect saved goal == "calm"`: what the server has of a root state
/// saved as the person goes.
pub(crate) const SAVED: &str = "saved";

/// `offline` is [`OFFLINE`], also a failure's code.
pub(crate) const ONLINE: &str = "online";

pub(crate) const SENT: &str = "sent";

pub(crate) const CALLED: &str = "called";

/// `create_contact answers id="c_1"` in a test.
pub(crate) const ANSWERS: &str = "answers";

/// `create_contact fails "timeout"`: a send that is out fails.
pub(crate) const FAILS: &str = "fails";

/// `call book_call email="ana@example.com"`: a test's first step starts
/// a send's steps.
pub(crate) const CALL: &str = "call";

/// `expect has "id"`: the element is there on the component on top.
pub(crate) const HAS: &str = "has";

/// `expect missing "id"`: the element is not there.
pub(crate) const MISSING: &str = "missing";

/// `swipe`: the sheet on top is swiped down.
pub(crate) const SWIPE: &str = "swipe";

/// `navigate "/plans?code=FRIEND"`: an opened link's address handed to the
/// root's `on navigate` line, as an app hands it.
pub(crate) const NAVIGATE: &str = "navigate";

/// After `navigate "<address>"`: the address is expected turned away.
pub(crate) const REFUSED: &str = "refused";

/// `size 390x844`: the size each presented page is given, in points.
pub(crate) const SIZE: &str = "size";

/// What joins a size's width and its height: `390x844`.
pub(crate) const SIZE_BY: char = 'x';

/// `prefer prefers-color-scheme dark`: what the person's device prefers.
pub(crate) const PREFER: &str = "prefer";

/// One thing `prefer` names, with [`DARK`] or [`LIGHT`] after it.
pub(crate) const PREFERS_COLOR_SCHEME: &str = "prefers-color-scheme";

/// Another thing `prefer` names, with [`REDUCE`] or [`NO_PREFERENCE`] after it.
pub(crate) const PREFERS_REDUCED_MOTION: &str = "prefers-reduced-motion";

/// Value of [`PREFERS_REDUCED_MOTION`]: the person asked for less motion.
pub(crate) const REDUCE: &str = "reduce";

/// Value of [`PREFERS_REDUCED_MOTION`]: no request for less motion.
pub(crate) const NO_PREFERENCE: &str = "no-preference";

/// `text-size 23`: the person's body text size, one `rem`.
pub(crate) const TEXT_SIZE: &str = "text-size";

/// `wait 1s`: in a `take`, pauses the take's own clock.
pub(crate) const WAIT: &str = "wait";

/// `flick "feed" up`: a ballistic flick whose motion carries on.
pub(crate) const FLICK: &str = "flick";

/// `drag "card" by 120 0`: drags an element with `-primer-drag-timeline=`,
/// a `scene3d`, a `canvas`, or a `model3d` with `orbit` enabled.
pub(crate) const DRAG: &str = "drag";

/// `pull sheet by 0 180`: pulls the sheet on top by x and y points.
pub(crate) const PULL: &str = "pull";

/// After `tap "<id>"`: taps the element twice.
pub(crate) const TWICE: &str = "twice";

/// Direction after `swipe "<id>"` or `flick "<id>"`.
pub(crate) const UP: &str = "up";

/// Direction after `swipe "<id>"` or `flick "<id>"`.
pub(crate) const DOWN: &str = "down";

/// Direction after `swipe "<id>"` or `flick "<id>"`.
pub(crate) const LEFT: &str = "left";

/// Direction after `swipe "<id>"` or `flick "<id>"`.
pub(crate) const RIGHT: &str = "right";

/// Before `<x> <y>` after `scroll "<id>"`, `drag "<id>"` or `pull sheet`.
pub(crate) const BY: &str = "by";

/// After a `tap` or `press` in a `take`: how long the finger stays down.
pub(crate) const HOLD: &str = "hold";

/// The pacing words that may follow a step of a `take`.
pub(crate) const PACING_WORDS: &[&str] = &[HOLD, DURATION, AT, FROM];

/// `slide "vol" 75`: sets a `slider` to a numeric value in a test.
pub(crate) const SLIDE: &str = "slide";

/// `expect focused "email"` / `expect focused none`: asserts which control holds focus.
pub(crate) const FOCUSED: &str = "focused";

/// A word a step of a test begins with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StepWord {
    Given,
    Provide,
    Clock,
    Event,
    Tap,
    Type,
    Slide,
    Select,
    Focus,
    Blur,
    App,
    Offline,
    Online,
    On,
    Expect,
    Call,
    Swipe,
    Navigate,
    Size,
    Prefer,
    TextSize,
    Wait,
    Press,
    Flick,
    Scroll,
    Drag,
    Pull,
    Back,
}

/// Every word a step of a test begins with, in the order a message names
/// them. The reader dispatches a step on this table and names it when a
/// step begins with none of them; the steps a name begins otherwise are
/// `<send> answers` and `<send> fails`, so no send may be named one of
/// these (`check::names`).
pub(crate) const STEP_WORDS: &[(&str, StepWord)] = &[
    (GIVEN, StepWord::Given),
    (PROVIDE, StepWord::Provide),
    (CLOCK, StepWord::Clock),
    (EVENT, StepWord::Event),
    (TAP, StepWord::Tap),
    (TYPE, StepWord::Type),
    (SLIDE, StepWord::Slide),
    (SELECT, StepWord::Select),
    (FOCUS, StepWord::Focus),
    (BLUR, StepWord::Blur),
    (APP, StepWord::App),
    (OFFLINE, StepWord::Offline),
    (ONLINE, StepWord::Online),
    (ON, StepWord::On),
    (EXPECT, StepWord::Expect),
    (CALL, StepWord::Call),
    (SWIPE, StepWord::Swipe),
    (NAVIGATE, StepWord::Navigate),
    (SIZE, StepWord::Size),
    (PREFER, StepWord::Prefer),
    (TEXT_SIZE, StepWord::TextSize),
    (WAIT, StepWord::Wait),
    (PRESS, StepWord::Press),
    (FLICK, StepWord::Flick),
    (SCROLL, StepWord::Scroll),
    (DRAG, StepWord::Drag),
    (PULL, StepWord::Pull),
    (BACK, StepWord::Back),
];

/// The step words that set what the person's device gives the
/// Experience: before a test's first step, at the top of a test file, or
/// between steps as a change.
pub(crate) const SETTING_WORDS: &[&str] = &[SIZE, PREFER, TEXT_SIZE];

/// The step word spelled `name`, if one is.
pub(crate) fn step_word(name: &str) -> Option<StepWord> {
    STEP_WORDS.iter().find(|(spelling, _)| *spelling == name).map(|(_, word)| *word) // unmetered: a fixed list of words
}

pub(crate) const WORDS: &[Word] = &[
    word(GIVEN, Place::Step, "Before the first step, says what a read answers as the test begins: `given pro = false`, or one field, `given who.plan = \"free\"`.", WEEKLY),
    word(PROVIDE, Place::Step, "Sets the capabilities provided to the program during a test: `provide drafts.read, experiments.read` or `provide none`.", PROVIDE_EXAMPLE),
    word(CLOCK, Place::Step, "Moves the person's clock: `to` a time of day, or `+` a length of time.", EVENING),
    word(TO, Place::Step, "After `clock`, moves the clock forward to the next time it shows the time of day written after it.", EVENING),
    word(PLUS, Place::Step, "After `clock`, moves the clock on by the length of time written straight after it: `clock +2d`.", EVENING),
    word(EVENT, Place::Step, "The event happens, with its values by name: `event signed_up plan=\"free\"`. The root must hear it.", HEARD),
    word(TAP, Place::Step, "The person taps the element with this quoted `id`; it fails if not there.", HELLO),
    word(TYPE, Place::Step, "The person types into the `input` with this quoted `id`: the quoted text after it replaces what was there, or `key \"Enter\"` presses Return.", FIELD),
    word(SLIDE, Place::Step, "Moves the `slider` with this quoted `id` to the number after it (clamped and snapped to `step`).", CONTROLS),
    word(SELECT, Place::Step, "Chooses the option with the quoted `value` in the `select` with this quoted `id`.", CONTROLS),
    word(FOCUS, Place::Step, "Moves keyboard focus to the focusable control with this quoted `id`.", OVERLAY_AND_FOCUS),
    word(BLUR, Place::Step, "Moves keyboard focus away from the currently focused control with this quoted `id`, running its `blur=` action.", OVERLAY_AND_FOCUS),
    word(FOCUSED, Place::Step, "After `expect`, asserts that the quoted `id` (or `none`) currently holds focus.", OVERLAY_AND_FOCUS),
    word(
        SWIPE,
        Place::Step,
        "Swipes the sheet on top down, `swipe back` from the edge, or `swipe \"<id>\" <dir>` on an element.",
        SHOP,
    ),
    word(
        BACK,
        Place::Step,
        "Alone, performs the platform's own back action on the top page or sheet; after `swipe`, swipes the pushed page on top from the edge.",
        SHOP,
    ),
    word(
        NAVIGATE,
        Place::Step,
        "Hands the root's `on navigate` line the location a quoted address names, as an opened link does: `navigate \"/plans?code=FRIEND\"`.",
        NAVIGATED,
    ),
    word(
        REFUSED,
        Place::Step,
        "After `navigate \"/plans\"`, expects the address turned away: not open, no `on navigate` in the root, or no route matches and no `notfound` row.",
        NAVIGATED,
    ),
    word(APP, Place::Step, "With `closes` or `opens`, the app closes, or opens again.", EVENING),
    word(CLOSES, Place::Step, "After `app`, the app closes, and the person is away until it opens.", EVENING),
    word(OPENS, Place::Step, "After `app`, the app opens again, and the person is back.", EVENING),
    word(EXPECT, Place::Step, "Checks `route`, `held`, `ended`, `state`, `saved`, `text`, `has`, `missing`, `sent`, `called`, `haptic`, `status-bar`, `home-bar`, or `not`.", HELLO),
    word(ANSWERS, Place::Step, "After the name of a send with an answer type, answers the oldest send of it that is out, with the answer's fields, `name=value`.", PURCHASE),
    word(FAILS, Place::Step, "After a send with an answer type, its oldest send out fails, with a quoted code such as `\"timeout\"`, else `\"error\"`, and any `reason=`.", PURCHASE),
    word(ROUTE, Place::Step, "After `expect`, names the route on top, or `none`.", HELLO),
    word(NONE, Place::Step, "After `expect route`, says nothing is showing.", HELLO),
    word(HELD, Place::Step, "After `expect`, names whether an Experience is open on the device the steps act on (`client`), or on no device and the server has it (`server`).", EVENING),
    word(ENDED, Place::Step, "After `expect`, says the Experience is over.", HELLO),
    word(STATE, Place::Step, "After `expect`, a root state, derive, mutation or resource, `==` or `!=` and a value; or `pending(x)`, `failed(x)` or `current(x)`, `not` to deny.", PURCHASE),
    word(SAVED, Place::Step, "After `expect`, a root state saved as the person goes, `==` or `!=` and a value: what the server has for it.", HOST),
    word("==", Place::Step, "Between what `expect state` or `expect text` reads and its value.", PURCHASE),
    word("!=", Place::Step, "Between what `expect state` reads and a value it does not hold.", PURCHASE),
    word(TEXT, Place::Step, "After `expect`, an `id`, `==` and the words it shows, or the text in an `input`.", HELLO),
    word(HAS, Place::Step, "After `expect`, the element with this `id` is there.", HELLO),
    word(MISSING, Place::Step, "After `expect`, the element with this `id` is not there.", HELLO),
    word(SENT, Place::Step, "After `expect`, a send with no answer type and its fields, `name=value`: exactly one such send since the last line that named it.", HOST),
    word(NOT, Place::Step, "After `expect`, before `sent` or `called`: no such send since the last line naming it; before `pending(x)`, `failed(x)` or `current(x)`, it is false.", HOST),
    word(CALLED, Place::Step, "After `expect`, a send with an answer type and its parameters, `name=value`: exactly one such call since the last line that named it.", HOST),
    word(HAPTIC, Place::Step, "After `expect` or `expect not`, checks client action haptics since the last haptic expectation: `expect haptic \"success\" intensity=0.8`.", HAPTICS),
    word(INTENSITY, Place::Step, "Optional expected strength on `expect haptic`, matched within `1e-4`: `expect haptic \"success\" intensity=0.8`.", HAPTICS),
    word(STATUS_BAR, Place::Step, "After `expect`, checks the resolved status bar: `\"light-content\"`, `\"dark-content\"`, or `\"hidden\"`.", SYSTEM_BARS),
    word(HOME_BAR, Place::Step, "After `expect`, checks the resolved home bar: `\"light-content\"`, `\"dark-content\"`, or `\"auto-hide\"`.", SYSTEM_BARS),
    word(CALL, Place::Step, "As a test's first step, starts the steps of a send, with its parameters `name=value`, as the server does when it is sent.", CONNECTOR),
    word(OFFLINE, Place::Step, "The person's device loses its connection: `device.onLine` reads false, and nothing reaches the server.", HOST),
    word(ONLINE, Place::Step, "The person's device is connected again, and `device.onLine` reads true.", HOST),
    word(ON, Place::Step, "Names one of the person's devices, `on ipad`: the steps after it act on it. A name's first use is a device with the app closed and a connection.", TWO_DEVICES),
    word(SIZE, Place::Step, "The size each page is given, in points: `size 390x844`.", SETTINGS),
    word(PREFER, Place::Step, "What the person's device prefers: `prefer prefers-color-scheme dark` or `prefer prefers-reduced-motion reduce`.", SETTINGS),
    word(TEXT_SIZE, Place::Step, "The person's body text size in points, which is one `rem`: `text-size 23`.", SETTINGS),
    word(WAIT, Place::Step, "In a `take`, pauses the take's own clock for the length of time written after it: `wait 1s`.", TAKE_PACING),
    word(PRESS, Place::Step, "The person presses and holds the element with this quoted `id`, or with `key \"<name>\"` presses a keyboard key.", OVERLAY_AND_FOCUS),
    word(KEY, Place::Step, "After `press` or `type \"<id>\"`, names a keyboard key in quotes such as `press key \"Escape\"` or `type \"name\" key \"Enter\"`.", OVERLAY_AND_FOCUS),
    word(TWICE, Place::Step, "After `tap \"<id>\"`, taps the element twice.", TAKE_PACING),
    word(UP, Place::Step, "Direction after `swipe \"<id>\"` or `flick \"<id>\"`.", TAKE_PACING),
    word(DOWN, Place::Step, "Direction after `swipe \"<id>\"` or `flick \"<id>\"`.", TAKE_PACING),
    word(LEFT, Place::Step, "Direction after `swipe \"<id>\"` or `flick \"<id>\"`.", TAKE_PACING),
    word(RIGHT, Place::Step, "Direction after `swipe \"<id>\"` or `flick \"<id>\"`.", TAKE_PACING),
    word(FLICK, Place::Step, "The person flicks the element with this quoted `id` in a direction (`up`, `down`, `left`, `right`) so motion carries on.", TAKE_PACING),
    word(SCROLL, Place::Step, "The person scrolls the `scroll` element with this quoted `id` by x and y points: `scroll \"feed\" by 0 -240`.", TAKE_PACING),
    word(DRAG, Place::Step, "The person drags a `-primer-drag-timeline=`, `scene3d`, `canvas`, or orbiting `model3d` element by x and y points: `drag \"card\" by 120 0`.", TAKE_PACING),
    word(PULL, Place::Step, "With `sheet by <x> <y>`, pulls the sheet on top by x and y points: `pull sheet by 0 180`.", TAKE_PACING),
    word(SHEET, Place::Step, "After `pull`, names the sheet on top: `pull sheet by 0 180`.", TAKE_PACING),
    word(BY, Place::Step, "After `scroll \"<id>\"`, `drag \"<id>\"` or `pull sheet`, before the x and y point offsets.", TAKE_PACING),
    word(HOLD, Place::Step, "In a `take`, sets how long the finger stays down on a `tap` or `press`: `hold=500ms`.", TAKE_PACING),
    word(DURATION, Place::Step, "In a `take`, sets how long a `swipe`, `flick`, `scroll`, `drag`, `pull sheet` or `type` lasts: `duration=600ms`.", TAKE_PACING),
    word(AT, Place::Step, "In a `take`, places the step at a moment on the take's own clock from its start: `at=2s`.", TAKE_PACING),
    word(FROM, Place::Step, "In a `take`, sets where on an element's box the finger starts, as shares from 0 to 1: `from=0.2 0.5`.", TAKE_PACING),
];
