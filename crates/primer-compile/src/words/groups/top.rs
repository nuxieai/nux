#[allow(unused_imports)]
use primer_plan::property::words::{CHANGE, ITALIC, SUBMIT, VALUE};
#[allow(unused_imports)]
use crate::syntax::{Operator, Side, Unit};
#[allow(unused_imports)]
use super::super::*;
#[allow(unused_imports)]
use super::super::examples::*;

pub(crate) const ORDER: u32 = 0;

pub(crate) const USE: &str = "use";

pub(crate) const AS: &str = "as";

pub(crate) const EXPORT: &str = "export";

pub(crate) const FROM: &str = "from";

/// `goal "$purchase_completed" within 14d` at the top of the root file.
pub(crate) const GOAL: &str = "goal";

/// `within 14d` on a top-level `goal` line.
pub(crate) const WITHIN: &str = "within";

/// Refused spellings on a `goal` line that name a segment (`goal.segment`).
pub(crate) const SEGMENT: &str = "segment";
pub(crate) const IN_SEGMENT: &str = "in_segment";

pub(crate) const COMPONENT: &str = "component";

/// `component Progress transferable`: after a component's name, says one
/// living instance of it flies between two of its uses with the same `id`.
pub(crate) const TRANSFERABLE: &str = "transferable";

pub(crate) const SHAPE: &str = "shape";

pub(crate) const RESOURCE: &str = "resource";

/// `send notify(text: string)  needs server` (with optional indented server steps)
/// at the top of a file, and the line `send booking = book(slot=slot)` that
/// sends into a mutation.
pub(crate) const SEND: &str = "send";

/// `source check(name: string): Answer  needs server`: what a host answers
/// without changing anything, which a `resource` of the root asks.
pub(crate) const SOURCE: &str = "source";

pub(crate) const FN: &str = "fn";

/// `export operation summarize(id: string): Summary`: a bounded exported operation.
pub(crate) const OPERATION: &str = "operation";

/// `needs drafts.read, draft`: declares capabilities required by a host
/// extern, tag, or `export operation`.
pub(crate) const NEEDS: &str = "needs";

pub(crate) const DERIVE: &str = "derive";

/// `style Card`: a reused look, which an element takes with [`CLASS`].
pub(crate) const STYLE: &str = "style";

/// `theme`: the colors the Experience names.
pub(crate) const THEME: &str = "theme";

/// `ink = light-dark(#432D25, #F3E9E0)`: a color in light, then in dark,
/// as CSS writes one.
pub const LIGHT_DARK: &str = "light-dark";

/// `color-scheme="dark"`: the scheme an element and everything in it is
/// drawn in.
pub const COLOR_SCHEME: &str = "color-scheme";
/// `status-bar=...`: system status bar appearance on a component's root element.
pub const STATUS_BAR: &str = primer_plan::property::words::STATUS_BAR;
/// `home-bar=...`: system home/navigation bar appearance on a component's root element.
pub const HOME_BAR: &str = primer_plan::property::words::HOME_BAR;

/// `env(safe-area-inset-top)`: a length the client gives, the room one
/// side of the screen keeps clear.
pub const ENV: &str = "env";

/// `calc(env(safe-area-inset-top) + 24)`: a length worked out from
/// lengths and numbers.
pub const CALC: &str = "calc";

/// `1.5rem`: a length that follows the person's text size, written
/// straight after a number. `1rem` is their body text size.
pub const REM: &str = "rem";

/// The names `env()` takes: the safe area's insets, in the order top,
/// right, bottom, left, as the sides of a box are written.
pub const SAFE_AREA_INSETS: [&str; 4] = ["safe-area-inset-top", "safe-area-inset-right", "safe-area-inset-bottom", "safe-area-inset-left"];

/// `env(width)`: the available width of the presented surface, in points.
pub const ENV_WIDTH: &str = "width";
/// `env(height)`: the available height of the presented surface, in points.
pub const ENV_HEIGHT: &str = "height";
/// `env(locale)`: the person's BCP-47 locale tag, as text.
pub const ENV_LOCALE: &str = "locale";
/// `env(platform)`: the client platform (`"ios"`, `"android"`, `"web"`).
pub const ENV_PLATFORM: &str = "platform";
/// `env(keyboard-inset-height)`: the height of the visible soft keyboard from the screen's bottom edge, in points.
pub const ENV_KEYBOARD_INSET_HEIGHT: &str = "keyboard-inset-height";
/// `env(bottom-inset)`: `max(safe-area-inset-bottom, keyboard-inset-height)`, in points.
pub const ENV_BOTTOM_INSET: &str = "bottom-inset";

/// The words `color-scheme` takes.
pub(crate) const LIGHT: &str = "light";

pub(crate) const DARK: &str = "dark";

pub(crate) const WORDS: &[Word] = &[
    word(USE, Place::Top, "Brings names another file declares into this file: `use Welcome from \"welcome\"`.", HELLO),
    word(AS, Place::Top, "Renames an imported declaration locally inside a `use` line: `use get as exp_get from \"workspace/experiences\"`.", EXPORTS_AND_ALIASES),
    word(EXPORT, Place::Top, "Marks a top-level declaration or `use` re-export public; once a file writes `export`, unmarked declarations stay private.", EXPORTS_AND_ALIASES),
    word(FROM, Place::Top, "Ends a `use` with the quoted path its names come from, or, after a `style`'s name, names the style it starts from.", HELLO),
    word(COMPONENT, Place::Top, "Declares a component, whose members are the lines indented beneath it; one with a `view` can be shown by a route.", HELLO),
    word(
        TRANSFERABLE,
        Place::Top,
        "After a component's name: a `move` row flies one living instance of it between two uses with the same `id`, keeping what it holds.",
        TRANSFERS,
    ),
    word(ROUTES, Place::Top, "At the top of the root's file, names the router and its routes: `routes nav`, then a row for each, a name and a path, `detail \"/detail/:id\"`.", SHOP),
    word(
        NOTFOUND,
        Place::Top,
        "A row of `routes` named so is shown for an opened link's address that matches no route; its path has no parameters: `notfound \"/notfound\"`.",
        NAVIGATED,
    ),
    word(SHAPE, Place::Top, "Declares a record shape whose fields are `name: type` (or `name: type = default`) lines; `option<T>` fields default to `none`.", STREAK),
    word(ENUM, Place::Top, "Declares a closed associated-value enum at the top of a file, one case per indented line: `enum Panel`.", TAGGED_ENUMS),
    word(TYPE, Place::Top, "Declares a structural compile-time alias for a type: `type Status = enum<\"draft\", \"running\">`.", TYPE_ALIASES_AND_COALESCE),
    word(RESOURCE, Place::Top, "Declares a host resource with `needs`: `resource year: Year  needs server` or `needs client`.", HOST),
    word(SEND, Place::Top, "Declares a host call or server step block: `send log(name: string, props?)  needs server`; `: Type` gives its answer.", HOST),
    word(SOURCE, Place::Top, "Declares a host query or server media steps: `source check(code): Answer  needs server`; omit `: Type` for typed reads.", HOST),
    word(FN, Place::Top, "Declares a function: its parameters and type, then `=` and the value it works out.", STREAK),
    word(
        OPERATION,
        Place::Top,
        "Declares a bounded exported operation: `export operation summarize(id: string): Summary`.",
        EXPORTED_OPERATION,
    ),
    word(
        NEEDS,
        Place::Top,
        "Declares capabilities on an extern, tag, task, action, or `export operation`: `needs client`, `needs server`, or `needs drafts.read`.",
        NEEDS_EXAMPLE,
    ),
    word(DERIVE, Place::Top, "Declares a value worked out from others, which any component of the file can read and nothing writes.", STREAK),
    word(STYLE, Place::Top, "Declares a look an element takes with `class=`: style properties beneath it, as in CSS, such as `padding=16`.", PLANS),
    word(THEME, Place::Top, "Declares the colors, one token a line, `ink = #hex` or `ink = \"light-dark(#hex, #hex)\"`, written in quotes where a color goes: `color=\"ink\"`.", PLANS),
    word(FONT, Place::Top, "Names a font file in the folder, or its files by weight and slant beneath it: `font \"Brand\" = \"assets/brand.ttf\"`.", PLANS),
    word(
        KEYFRAMES,
        Place::Top,
        "Declares an animation `animation=` plays: one frame a line, as `50% opacity=0.4`, or each moved element's quoted `id` with its frames beneath.",
        MOTION,
    ),
    word(
        HAPTIC,
        Place::Top,
        "Declares a named haptic preset alias (`haptic confirm = \"success\"`) or reusable multi-pulse pattern for `keyframes`.",
        HAPTICS,
    ),
    word(
        INTENSITY,
        Place::Top,
        "Optional `0..=1` default strength on a top-level `haptic` preset alias: `haptic tap = \"light\" intensity=0.6`.",
        HAPTICS,
    ),
    word(EVENT, Place::Top, "Something that happens, with values, that an Experience can start on: `event client signed_up(plan: string)`.", HEARD),
    word(GOAL, Place::Top, "At the top of the root's file, names the one event this Experience measures and its time limit: `goal \"$purchase_completed\" within 14d`.", GOAL_LINE),
    word(WITHIN, Place::Top, "Sets the time limit on a `goal` line, in whole minutes up to 90 days: `goal \"$purchase_completed\" within 14d`.", GOAL_LINE),
];
