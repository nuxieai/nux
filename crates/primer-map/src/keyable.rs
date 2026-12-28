//! Keyable property metadata and shorthand longhand tables shared between
//! `primer-compile` and the editor runtime without pulling compiler tables.

/// The kind of value a keyable property takes in a `keyframes` frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyableValueKind {
    Number,
    Length,
    Color,
    Angle,
    Word,
    Path,
}

impl KeyableValueKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Number => "number",
            Self::Length => "length",
            Self::Color => "color",
            Self::Angle => "angle",
            Self::Word => "word",
            Self::Path => "path",
        }
    }
}

/// One property a `keyframes` frame can key, paired with its value kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyableProperty {
    pub name: &'static str,
    pub kind: KeyableValueKind,
}

/// Every keyable property paired with its [`KeyableValueKind`].
pub const KEYABLE_PROPERTIES: &[KeyableProperty] = &[
    KeyableProperty { name: "opacity", kind: KeyableValueKind::Number },
    KeyableProperty { name: "padding-top", kind: KeyableValueKind::Length },
    KeyableProperty { name: "padding-right", kind: KeyableValueKind::Length },
    KeyableProperty { name: "padding-bottom", kind: KeyableValueKind::Length },
    KeyableProperty { name: "padding-left", kind: KeyableValueKind::Length },
    KeyableProperty { name: "margin-top", kind: KeyableValueKind::Length },
    KeyableProperty { name: "margin-right", kind: KeyableValueKind::Length },
    KeyableProperty { name: "margin-bottom", kind: KeyableValueKind::Length },
    KeyableProperty { name: "margin-left", kind: KeyableValueKind::Length },
    KeyableProperty { name: "gap", kind: KeyableValueKind::Length },
    KeyableProperty { name: "flex-grow", kind: KeyableValueKind::Number },
    KeyableProperty { name: "flex-shrink", kind: KeyableValueKind::Number },
    KeyableProperty { name: "border-width", kind: KeyableValueKind::Length },
    KeyableProperty { name: "border-top-width", kind: KeyableValueKind::Length },
    KeyableProperty { name: "border-right-width", kind: KeyableValueKind::Length },
    KeyableProperty { name: "border-bottom-width", kind: KeyableValueKind::Length },
    KeyableProperty { name: "border-left-width", kind: KeyableValueKind::Length },
    KeyableProperty { name: "border-radius", kind: KeyableValueKind::Length },
    KeyableProperty { name: "border-top-left-radius", kind: KeyableValueKind::Length },
    KeyableProperty { name: "border-top-right-radius", kind: KeyableValueKind::Length },
    KeyableProperty { name: "border-bottom-right-radius", kind: KeyableValueKind::Length },
    KeyableProperty { name: "border-bottom-left-radius", kind: KeyableValueKind::Length },
    KeyableProperty { name: "background-color", kind: KeyableValueKind::Color },
    KeyableProperty { name: "box-shadow", kind: KeyableValueKind::Word },
    KeyableProperty { name: "filter", kind: KeyableValueKind::Word },
    KeyableProperty { name: "backdrop-filter", kind: KeyableValueKind::Word },
    KeyableProperty { name: "border-color", kind: KeyableValueKind::Color },
    KeyableProperty { name: "border-top-color", kind: KeyableValueKind::Color },
    KeyableProperty { name: "border-right-color", kind: KeyableValueKind::Color },
    KeyableProperty { name: "border-bottom-color", kind: KeyableValueKind::Color },
    KeyableProperty { name: "border-left-color", kind: KeyableValueKind::Color },
    KeyableProperty { name: "translate", kind: KeyableValueKind::Length },
    KeyableProperty { name: "rotate", kind: KeyableValueKind::Angle },
    KeyableProperty { name: "scale", kind: KeyableValueKind::Number },
    KeyableProperty { name: "font-size", kind: KeyableValueKind::Length },
    KeyableProperty { name: "letter-spacing", kind: KeyableValueKind::Length },
    KeyableProperty { name: "text-decoration", kind: KeyableValueKind::Word },
    KeyableProperty { name: "fill", kind: KeyableValueKind::Color },
    KeyableProperty { name: "stroke", kind: KeyableValueKind::Color },
    KeyableProperty { name: "stroke-width", kind: KeyableValueKind::Number },
    KeyableProperty { name: "stroke-dasharray", kind: KeyableValueKind::Length },
    KeyableProperty { name: "stroke-dashoffset", kind: KeyableValueKind::Number },
    KeyableProperty { name: "trim-start", kind: KeyableValueKind::Number },
    KeyableProperty { name: "trim-end", kind: KeyableValueKind::Number },
    KeyableProperty { name: "trim-offset", kind: KeyableValueKind::Number },
    KeyableProperty { name: "visibility", kind: KeyableValueKind::Word },
    KeyableProperty { name: "d", kind: KeyableValueKind::Path },
];

const SVG_PARTS: &[&str] = &[
    "g", "path", "circle", "ellipse", "rect", "line", "polyline", "polygon",
];

const PART_KEYED: &[&str] = &[
    "fill",
    "stroke",
    "stroke-width",
    "stroke-dasharray",
    "stroke-dashoffset",
    "trim-start",
    "trim-end",
    "trim-offset",
    "rotate",
    "scale",
    "translate",
    "d",
];

const PART_PAINT_KEYED: &[&str] = &[
    "fill",
    "stroke",
    "stroke-width",
    "stroke-dasharray",
    "stroke-dashoffset",
    "trim-start",
    "trim-end",
    "trim-offset",
];

const DRAWN_VIEW_TAGS: &[&str] = &[
    "column", "row", "box", "stack", "scroll", "spacer", "text", "image", "symbol", "svg",
    "video", "button", "input", "overlay", "canvas", "shader", "model3d", "scene3d",
];

const TEXT_ONLY_KEYABLE: &[&str] = &["font-size", "letter-spacing", "text-decoration"];
const FLEX_CONTAINER_KEYABLE: &[&str] = &["gap"];

/// Whether `tag` (a drawn view tag or an inline SVG part tag) can key
/// `property` inside a `keyframes` block.
pub fn keyable_applies(tag: &str, property: &str) -> bool {
    if !KEYABLE_PROPERTIES.iter().any(|prop| prop.name == property) {
        return false;
    }
    if SVG_PARTS.contains(&tag) {
        if property == "d" {
            return tag == "path";
        }
        return property == "opacity" || PART_KEYED.contains(&property);
    }
    if tag == "svg" {
        if property == "d" {
            return false;
        }
        if PART_PAINT_KEYED.contains(&property) {
            return true;
        }
        return keyable_view_look_applies(tag, property);
    }
    if property == "d" || PART_PAINT_KEYED.contains(&property) {
        return false;
    }
    keyable_view_look_applies(tag, property)
}

fn keyable_view_look_applies(tag: &str, property: &str) -> bool {
    if !DRAWN_VIEW_TAGS.contains(&tag) {
        return false;
    }
    if TEXT_ONLY_KEYABLE.contains(&property) {
        return matches!(tag, "text" | "input" | "button");
    }
    if FLEX_CONTAINER_KEYABLE.contains(&property) {
        return matches!(tag, "column" | "row" | "box" | "button" | "stack" | "scroll" | "overlay");
    }
    true
}

/// Every keyable property accepted on `tag`, in [`KEYABLE_PROPERTIES`] order.
pub fn keyable_properties(tag: &str) -> Vec<KeyableProperty> {
    KEYABLE_PROPERTIES
        .iter()
        .copied()
        .filter(|prop| keyable_applies(tag, prop.name))
        .collect()
}

/// The four side/corner longhands covered by a shorthand property name.
pub(crate) fn longhands(name: &str) -> Option<[&'static str; 4]> {
    match name {
        "padding" => Some(["padding-top", "padding-right", "padding-bottom", "padding-left"]),
        "margin" => Some(["margin-top", "margin-right", "margin-bottom", "margin-left"]),
        "border-width" => Some([
            "border-top-width",
            "border-right-width",
            "border-bottom-width",
            "border-left-width",
        ]),
        "border-color" => Some([
            "border-top-color",
            "border-right-color",
            "border-bottom-color",
            "border-left-color",
        ]),
        "border-style" => Some([
            "border-top-style",
            "border-right-style",
            "border-bottom-style",
            "border-left-style",
        ]),
        "border-radius" => Some([
            "border-top-left-radius",
            "border-top-right-radius",
            "border-bottom-right-radius",
            "border-bottom-left-radius",
        ]),
        _ => None,
    }
}

/// Whether `name` is `property` or one of its shorthand-covered parts
/// (four sides/corners, or `font-size` / `font-weight` for `font`).
pub(crate) fn touches(name: &str, property: &str) -> bool {
    name == property
        || longhands(property).is_some_and(|sides| sides.contains(&name))
        || (property == "font" && matches!(name, "font-size" | "font-weight"))
}
