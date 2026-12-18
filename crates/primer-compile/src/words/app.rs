//! Vocabulary admitted only under `profile = "app"` (`CheckOptions::app_profile`).
//!
//! Kept outside `words::LOOK` and `words::WORDS` so customer `profile = "experience"`
//! checks, error suggestions, and word-table tests stay 100% isolated.

use super::{Sign, Takes};

/// App-profile CSS `flex-wrap` keywords.
pub(crate) const FLEX_WRAP_WORDS: &[&str] = &["nowrap", "wrap", "wrap-reverse"];
/// App-profile CSS `align-content` keywords.
pub(crate) const ALIGN_CONTENT_WORDS: &[&str] = &[
    "normal",
    "flex-start",
    "flex-end",
    "center",
    "stretch",
    "space-between",
    "space-evenly",
    "space-around",
];
/// App-profile CSS `overflow-x` / `overflow-y` keywords.
pub(crate) const OVERFLOW_AXIS_WORDS: &[&str] = &["visible", "clip", "hidden", "scroll", "auto"];
/// App-profile CSS `font-variant-numeric` keywords.
pub(crate) const FONT_VARIANT_NUMERIC_WORDS: &[&str] = &["normal", "tabular-nums"];
/// App-profile CSS `cursor` keywords.
pub(crate) const CURSOR_WORDS: &[&str] = &[
    "default",
    "pointer",
    "text",
    "grab",
    "grabbing",
    "move",
    "crosshair",
    "not-allowed",
    "ew-resize",
    "ns-resize",
    "nwse-resize",
    "nesw-resize",
    "col-resize",
    "row-resize",
];

/// Style properties admitted only under `profile = "app"`.
pub(crate) const APP_LOOK: &[(&str, Takes)] = &[
    ("z-index", Takes::Points(Sign::Any)),
    ("flex-wrap", Takes::Keyword(FLEX_WRAP_WORDS)),
    ("align-content", Takes::Keyword(ALIGN_CONTENT_WORDS)),
    ("row-gap", Takes::Length(Sign::AtLeastZero)),
    ("column-gap", Takes::Length(Sign::AtLeastZero)),
    ("overflow-x", Takes::Keyword(OVERFLOW_AXIS_WORDS)),
    ("overflow-y", Takes::Keyword(OVERFLOW_AXIS_WORDS)),
    ("font-variant-numeric", Takes::Keyword(FONT_VARIANT_NUMERIC_WORDS)),
    ("cursor", Takes::Keyword(CURSOR_WORDS)),
    ("backdrop-blur", Takes::Points(Sign::AtLeastZero)),
];

/// What an app-profile-only style property takes, if `name` is one.
pub(crate) fn app_takes(name: &str) -> Option<Takes> {
    APP_LOOK.iter().find(|(known, _)| *known == name).map(|(_, takes)| *takes)
}

/// `:hover` style part name.
pub(crate) const HOVER: &str = "hover";
/// `:focus-visible` style part name.
pub(crate) const FOCUS_VISIBLE: &str = "focus-visible";
/// Style parts admitted only under `profile = "app"`.
pub(crate) const APP_STYLE_PARTS: &[&str] = &[HOVER, FOCUS_VISIBLE];

/// Properties accepted inside `:hover`.
pub(crate) const HOVER_PROPERTIES: &[&str] = &["background-color", "opacity", "color", "border-color"];
/// Internal synthetic look names placed from `:hover`.
pub(crate) const HOVER_BACKGROUND_COLOR: &str = "hover-background-color";
pub(crate) const HOVER_OPACITY: &str = "hover-opacity";
pub(crate) const HOVER_COLOR: &str = "hover-color";
pub(crate) const HOVER_BORDER_COLOR: &str = "hover-border-color";
pub(crate) const HOVER_KEYS: [&str; 4] = [
    HOVER_BACKGROUND_COLOR,
    HOVER_OPACITY,
    HOVER_COLOR,
    HOVER_BORDER_COLOR,
];

/// Properties accepted inside `:focus-visible`.
pub(crate) const FOCUS_VISIBLE_PROPERTIES: &[&str] = &["outline-color", "border-color"];
/// Internal synthetic look name placed from `:focus-visible`.
pub(crate) const FOCUS_RING_COLOR: &str = "focus-ring-color";

/// All synthetic internal look names placed from app-profile style parts.
#[cfg(test)]
pub(crate) const APP_PART_KEYS: [&str; 5] = [
    HOVER_BACKGROUND_COLOR,
    HOVER_OPACITY,
    HOVER_COLOR,
    HOVER_BORDER_COLOR,
    FOCUS_RING_COLOR,
];

/// Overlay and escape-hatch element attributes admitted under `profile = "app"`.
pub(crate) const POPOVER: &str = "popover";
pub(crate) const POPOVER_TARGET: &str = "popovertarget";
pub(crate) const COMMAND_FOR: &str = "commandfor";
pub(crate) const COMMAND: &str = "command";
pub(crate) const HATCH: &str = "hatch";
pub(crate) const DATA_PREFIX: &str = "data-";

/// Valid `popover="..."` values.
pub(crate) const POPOVER_MODES: &[&str] = &["auto", "manual"];
/// Valid `command="..."` values.
pub(crate) const COMMAND_NAMES: &[&str] = &[
    "show-popover",
    "toggle-popover",
    "hide-popover",
    "show-modal",
    "close",
];

/// Desktop event attribute names admitted under `profile = "app"`.
pub(crate) const EVENT_HOVER: &str = "hover";
pub(crate) const EVENT_CONTEXTMENU: &str = "contextmenu";
pub(crate) const EVENT_DBLCLICK: &str = "dblclick";
pub(crate) const EVENT_KEY: &str = "key";
pub(crate) const EVENT_KEYUP: &str = "keyup";

/// Emitted `HandlerRow` event names for desktop events.
pub(crate) const PLAN_EVENT_HOVER: &str = "hover";
pub(crate) const PLAN_EVENT_CONTEXTMENU: &str = "contextmenu";
pub(crate) const PLAN_EVENT_DBLCLICK: &str = "dblclick";
pub(crate) const PLAN_EVENT_KEYDOWN: &str = "keydown";
pub(crate) const PLAN_EVENT_KEYUP: &str = "keyup";

/// Event attribute names admitted on registered host module tags (`[modules]`).
pub(crate) const HOST_MODULE_EVENTS: &[&str] = &["selection", "change", "ready", "fault", "message"];

/// Pure expression helper call names admitted under `profile = "app"`.
pub(crate) const BUILTIN_LENGTH: &str = "length";
pub(crate) const BUILTIN_ABS: &str = "abs";
pub(crate) const BUILTIN_MAP: &str = "map";
pub(crate) const BUILTIN_FILTER: &str = "filter";

/// Whether `name` is a valid `hatch="..."` identifier slug (`[a-z][a-z0-9_-]*`).
pub(crate) fn is_valid_hatch_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    if !first.is_ascii_lowercase() {
        return false;
    }
    bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

/// Whether `name` is a valid `data-*` attribute name (`data-[a-z][a-z0-9-]*`).
pub(crate) fn is_valid_data_attr_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix(DATA_PREFIX) else {
        return false;
    };
    let mut bytes = rest.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    if !first.is_ascii_lowercase() {
        return false;
    }
    bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}
