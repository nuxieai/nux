//! Extended Primer vocabulary (`:hover`, `:focus-visible`, popover/command
//! overlays, pointer/keyboard events, pure list/math builtins) plus trusted
//! host-only escape hatches (`hatch`, `data-*`, host module events).

/// `:hover` style part name.
pub(crate) const HOVER: &str = "hover";
/// `:focus-visible` style part name.
pub(crate) const FOCUS_VISIBLE: &str = "focus-visible";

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

/// Overlay attributes (universal) and trusted host escape-hatch attributes
/// (`hatch`, `data-*` gated by `HostFeatures::allow_hatches`).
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

/// Pointer and keyboard event attribute names.
pub(crate) const EVENT_HOVER: &str = "hover";
pub(crate) const EVENT_CONTEXTMENU: &str = "contextmenu";
pub(crate) const EVENT_DBLCLICK: &str = "dblclick";
pub(crate) const EVENT_KEY: &str = "key";
pub(crate) const EVENT_KEYUP: &str = "keyup";

/// Emitted `HandlerRow` event names for pointer and keyboard events.
pub(crate) const PLAN_EVENT_HOVER: &str = "hover";
pub(crate) const PLAN_EVENT_CONTEXTMENU: &str = "contextmenu";
pub(crate) const PLAN_EVENT_DBLCLICK: &str = "dblclick";
pub(crate) const PLAN_EVENT_KEYDOWN: &str = "keydown";
pub(crate) const PLAN_EVENT_KEYUP: &str = "keyup";

/// Event attribute names admitted on registered host module tags (`[modules]`).
pub(crate) const HOST_MODULE_EVENTS: &[&str] = &["selection", "change", "ready", "fault", "message"];

/// Pure expression helper call names.
pub(crate) const BUILTIN_LENGTH: &str = "length";
pub(crate) const BUILTIN_ABS: &str = "abs";
pub(crate) const BUILTIN_MAP: &str = "map";
pub(crate) const BUILTIN_FILTER: &str = "filter";
/// Bounded collection primitives (compile-only).
pub(crate) const BUILTIN_FIND: &str = "find";
pub(crate) const BUILTIN_ANY: &str = "any";
pub(crate) const BUILTIN_ALL: &str = "all";
pub(crate) const BUILTIN_COUNT: &str = "count";
pub(crate) const BUILTIN_CONTAINS: &str = "contains";
pub(crate) const BUILTIN_REMOVE: &str = "remove";
/// Bounded collection mutation helpers (PRMP v43).
pub(crate) const BUILTIN_APPEND: &str = "append";
pub(crate) const BUILTIN_TOGGLE: &str = "toggle";
/// Pure operation-only expression helpers lowered directly to bounded operation IR.
pub(crate) const BUILTIN_ROUND: &str = "round";
pub(crate) const BUILTIN_SUM: &str = "sum";
pub(crate) const BUILTIN_SORT_BY: &str = "sort_by";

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
