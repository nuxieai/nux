//! Icon symbol sets, bare aliases and spelling hints.

/// What parts a `symbol`'s name, a set's from the name of its icon:
/// `lucide:x`.
pub(crate) const SYMBOL_SET_MARK: char = ':';

/// The side of a `symbol`'s box with neither side written, in points.
pub(crate) const SYMBOL_SIDE: f64 = 24.0;

/// The icon sets a `symbol` names an icon of, as `set:name`. Their
/// drawings are handed in by whoever runs the compiler
/// ([`crate::Drawing`]); a set's names are those handed in.
pub const SYMBOL_SETS: &[&str] = &["heroicons", "lucide", "material-symbols", "ph", "solar", "tabler"];

/// The set each bare name draws from.
pub const SYMBOL_BARE_SET: &str = "lucide";

/// The names a `symbol` takes bare, each with the icon of
/// [`SYMBOL_BARE_SET`] it draws.
pub const SYMBOL_NAMES: &[(&str, &str)] = &[
    ("back", "arrow-left"),
    ("forward", "arrow-right"),
    ("arrow-up", "arrow-up"),
    ("arrow-down", "arrow-down"),
    ("chevron-left", "chevron-left"),
    ("chevron-right", "chevron-right"),
    ("chevron-up", "chevron-up"),
    ("chevron-down", "chevron-down"),
    ("close", "x"),
    ("checkmark", "check"),
    ("add", "plus"),
    ("minus", "minus"),
    ("checkmark-circle", "circle-check"),
    ("close-circle", "circle-x"),
    ("search", "search"),
    ("settings", "settings"),
    ("more", "ellipsis"),
    ("menu", "menu"),
    ("filter", "funnel"),
    ("share", "share"),
    ("send", "send"),
    ("delete", "trash-2"),
    ("edit", "pencil"),
    ("copy", "copy"),
    ("link", "link"),
    ("download", "download"),
    ("upload", "upload"),
    ("refresh", "refresh-cw"),
    ("home", "house"),
    ("person", "user"),
    ("people", "users"),
    ("bell", "bell"),
    ("mail", "mail"),
    ("message", "message-circle"),
    ("phone", "phone"),
    ("heart", "heart"),
    ("star", "star"),
    ("bookmark", "bookmark"),
    ("thumbs-up", "thumbs-up"),
    ("lock", "lock"),
    ("unlock", "lock-open"),
    ("shield", "shield"),
    ("eye", "eye"),
    ("eye-off", "eye-off"),
    ("calendar", "calendar"),
    ("clock", "clock"),
    ("camera", "camera"),
    ("photo", "image"),
    ("microphone", "mic"),
    ("speaker", "volume-2"),
    ("mute", "volume-x"),
    ("play", "play"),
    ("pause", "pause"),
    ("stop", "square"),
    ("info", "info"),
    ("alert", "triangle-alert"),
    ("help", "circle-help"),
    ("sparkles", "sparkles"),
    ("bolt", "zap"),
    ("flame", "flame"),
    ("trophy", "trophy"),
    ("crown", "crown"),
    ("gift", "gift"),
    ("cart", "shopping-cart"),
    ("chart", "chart-column"),
    ("sun", "sun"),
    ("moon", "moon"),
    ("globe", "globe"),
    ("pin", "map-pin"),
];

/// Other spellings of the bare names ([`SYMBOL_NAMES`]), each with
/// the bare name an author who wrote it meant: a `symbol` named by one is
/// refused, and the refusal offers that bare name as the nearest. None is
/// taken as a name.
pub const SYMBOL_SPELLINGS: &[(&str, &[&str])] = &[
    ("close", &["xmark", "cross", "times", "cancel", "dismiss"]),
    ("close-circle", &["xmark-circle", "x-circle"]),
    ("checkmark", &["tick", "done"]),
    ("checkmark-circle", &["check-circle"]),
    ("add", &["create", "new"]),
    ("delete", &["trash", "bin", "remove"]),
    ("edit", &["pen", "compose"]),
    ("settings", &["gear", "gearshape", "cog", "preferences"]),
    ("search", &["magnifyingglass", "magnifying-glass", "find"]),
    ("more", &["dots", "more-horizontal"]),
    ("menu", &["hamburger", "bars"]),
    ("back", &["arrow-back", "chevron-backward"]),
    ("forward", &["arrow-forward"]),
    ("chevron-left", &["chevron-back"]),
    ("chevron-right", &["chevron-forward"]),
    ("refresh", &["reload", "sync", "arrow-clockwise"]),
    ("person", &["profile", "account", "avatar"]),
    ("people", &["group", "team"]),
    ("mail", &["envelope", "email"]),
    ("message", &["chat", "bubble", "comment"]),
    ("bell", &["notification", "notifications"]),
    ("heart", &["favorite", "like"]),
    ("thumbs-up", &["thumbsup", "hand-thumbsup"]),
    ("unlock", &["unlocked"]),
    ("eye-off", &["eye-slash", "hide"]),
    ("photo", &["picture", "gallery"]),
    ("speaker", &["volume", "sound"]),
    ("mute", &["volume-off", "speaker-slash"]),
    ("alert", &["warning", "exclamationmark-triangle"]),
    ("help", &["question", "questionmark-circle"]),
    ("bolt", &["lightning"]),
    ("flame", &["fire"]),
    ("sparkles", &["sparkle", "magic"]),
    ("gift", &["present"]),
    ("cart", &["basket", "bag"]),
    ("chart", &["bar-chart", "graph"]),
    ("pin", &["location", "mappin"]),
    ("globe", &["world", "earth"]),
    ("clock", &["time"]),
    ("calendar", &["date"]),
    ("send", &["paperplane", "paper-plane"]),
    ("share", &["square-and-arrow-up", "export"]),
    ("copy", &["duplicate", "doc-on-doc"]),
];

/// The endings a name of a filled or outlined icon carries, which a bare
/// name does not: `heart-fill` is `heart`.
pub(crate) const SYMBOL_STYLE_ENDINGS: &[&str] = &["-fill", "-filled", "-solid", "-outline", "-outlined"];
