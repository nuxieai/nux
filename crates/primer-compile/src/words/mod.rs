//! Every keyword and mark the reader matches on, and nowhere else.
//!
//! No other file of this crate spells a keyword or a mark in a string. A
//! different spelling is a change to one line here and to the source
//! fixtures. Messages name a keyword through these constants too, so they
//! follow a change of spelling.
//!
//! A keyword is not reserved: `change` is a task's schedule and also an
//! input's attribute, `change=rename`. The reader matches a keyword only where
//! its form expects one. Only the words in [`NOT_VALUES`] can never be a value,
//! and only the words the checker gives a meaning (the types, the requests,
//! `here`, `pending`, `replace` and the values written out) can name
//! nothing in the namespace they mean themselves in (`check::names`);
//! `failed` and `failure` mean themselves only where they are called. The
//! words a step of a test begins with ([`STEP_WORDS`]) name no send, since
//! a send's name begins the step that answers it.
//!
//! The words a running Experience reads as well (an `input`'s events and
//! the key its binding writes, the slant and weight words, a length's
//! parts) are `primer_plan::property::words`'s; this table uses them from there.

use crate::refusals::File;

pub(crate) mod app;
mod examples;
pub(crate) mod groups;
pub(crate) mod looks;
mod svg;
mod symbols;

#[cfg(test)]
mod tests;

pub(crate) use examples::LUCIDE_X;
pub use groups::public::*;
pub(crate) use groups::internal::*;
pub use looks::public::*;
pub(crate) use looks::internal::*;
pub(crate) use svg::*;
pub use symbols::{SYMBOL_BARE_SET, SYMBOL_NAMES, SYMBOL_SETS, SYMBOL_SPELLINGS};
pub(crate) use symbols::{SYMBOL_SET_MARK, SYMBOL_SIDE, SYMBOL_STYLE_ENDINGS};

/// Every style property the language names: every property in [`LOOK`]
/// plus the CSS properties refused by name.
pub(crate) const STYLE_PROPERTIES: &[&str] = &flatten::STYLE_PROPERTIES;

/// The attributes of a tag that are not style properties, which go
/// on the tag and never in a style.
pub const TAG_ATTRIBUTES: &[&str] = &flatten::TAG_ATTRIBUTES;

/// The style properties a view's look is written with, and what each
/// takes. Every other property of [`STYLE_PROPERTIES`] is refused by name.
pub const LOOK: &[(&str, Takes)] = &flatten::LOOK;

/// Initial value of every property in [`LOOK`] as Nux source text, in the
/// same order as [`LOOK`]. Tag-specific overrides (`flex-direction` on `row`,
/// `flex-grow` on `spacer`, `overflow` on `image`/`symbol`/`svg`/`canvas`)
/// are resolved by [`look_initial`].
pub const LOOK_INITIAL: &[(&str, &str)] = &[
    ("opacity", "1"),
    ("width", "auto"),
    ("height", "auto"),
    ("padding", "0"),
    ("padding-top", "0"),
    ("padding-right", "0"),
    ("padding-bottom", "0"),
    ("padding-left", "0"),
    ("margin", "0"),
    ("margin-top", "0"),
    ("margin-right", "0"),
    ("margin-bottom", "0"),
    ("margin-left", "0"),
    ("gap", "0"),
    ("flex", "auto"),
    ("flex-direction", "column"),
    ("justify-content", "normal"),
    ("align-items", "normal"),
    ("background-color", "#00000000"),
    (BACKGROUND_IMAGE, NONE),
    (BOX_SHADOW, NONE),
    (FILTER, NONE),
    (BACKDROP_FILTER, NONE),
    (BORDER_RADIUS, "0"),
    ("border-top-left-radius", "0"),
    ("border-top-right-radius", "0"),
    ("border-bottom-right-radius", "0"),
    ("border-bottom-left-radius", "0"),
    ("border-width", "0"),
    ("border-top-width", "0"),
    ("border-right-width", "0"),
    ("border-bottom-width", "0"),
    ("border-left-width", "0"),
    ("border-color", "currentcolor"),
    ("border-top-color", "currentcolor"),
    ("border-right-color", "currentcolor"),
    ("border-bottom-color", "currentcolor"),
    ("border-left-color", "currentcolor"),
    ("border-style", "solid"),
    ("border-top-style", "solid"),
    ("border-right-style", "solid"),
    ("border-bottom-style", "solid"),
    ("border-left-style", "solid"),
    ("color", "#000000"),
    (FONT, "body"),
    (FONT_SIZE, "1rem"),
    (FONT_FAMILY, "System"),
    (FONT_WEIGHT, "400"),
    (FONT_STYLE, "normal"),
    ("line-height", "normal"),
    ("letter-spacing", "0"),
    ("text-align", "left"),
    (TEXT_DECORATION, NONE),
    (TEXT_OVERFLOW, "clip"),
    (WHITE_SPACE, "normal"),
    (TEXT_TRANSFORM, NONE),
    ("min-width", "auto"),
    ("min-height", "auto"),
    ("max-width", "auto"),
    ("max-height", "auto"),
    ("flex-grow", "0"),
    ("flex-shrink", "1"),
    ("flex-basis", "auto"),
    ("align-self", "auto"),
    ("aspect-ratio", "auto"),
    ("top", "auto"),
    ("right", "auto"),
    ("bottom", "auto"),
    ("left", "auto"),
    (TRANSLATE, "0 0"),
    (ROTATE, "0"),
    (SCALE, "1"),
    (TRANSITION, NONE),
    (VISIBILITY, "visible"),
    (OVERFLOW, "visible"),
];

/// Text-only look properties (refused on elements that show no text).
const TEXT_ONLY_LOOKS: &[&str] = &[
    FONT,
    FONT_SIZE,
    FONT_FAMILY,
    FONT_WEIGHT,
    FONT_STYLE,
    "line-height",
    "letter-spacing",
    "text-align",
    TEXT_DECORATION,
    TEXT_OVERFLOW,
    WHITE_SPACE,
    TEXT_TRANSFORM,
];

/// Flex-container layout properties.
const FLEX_CONTAINER_LOOKS: &[&str] = &["flex-direction", "justify-content", "align-items", "gap"];

/// Drawn view tags (the language's drawn tags plus library `canvas`, `shader`, `model3d`, `scene3d`).
const DRAWN_VIEW_TAGS: &[&str] = &[
    "column", "row", "box", STACK, SCROLL, SPACER, TEXT, IMAGE, SYMBOL, SVG, VIDEO, BUTTON, INPUT,
    crate::library::CANVAS, crate::library::SHADER, crate::library::MODEL3D, crate::library::SCENE3D,
];

/// The initial value of `property` on `tag` as Nux source text, applying
/// tag-specific defaults (`flex-direction` on `row`, `flex-grow` on `spacer`,
/// `overflow` on `image`/`symbol`/`svg`/`canvas`/`shader`/`model3d`/`scene3d`).
pub fn look_initial(tag: &str, property: &str) -> Option<&'static str> {
    match (tag, property) {
        ("row", "flex-direction") => Some("row"),
        (SPACER, "flex-grow") => Some("1"),
        (IMAGE | SYMBOL | SVG | crate::library::CANVAS | crate::library::SHADER | crate::library::MODEL3D | crate::library::SCENE3D, OVERFLOW) => Some("clip"),
        _ => LOOK_INITIAL.iter().find(|(name, _)| *name == property).map(|(_, value)| *value), // unmetered: fixed table
    }
}

/// Whether the view tag `tag` takes the look property `property`.
pub fn look_applies(tag: &str, property: &str) -> bool {
    if !DRAWN_VIEW_TAGS.contains(&tag) || !LOOK.iter().any(|(name, _)| *name == property) {
        return false;
    }
    if TEXT_ONLY_LOOKS.contains(&property) {
        return matches!(tag, TEXT | INPUT | BUTTON);
    }
    if FLEX_CONTAINER_LOOKS.contains(&property) {
        return matches!(tag, "column" | "row" | "box" | BUTTON | STACK | SCROLL);
    }
    true
}

/// Non-look attributes accepted by each drawn view tag.
const CONTAINER_ATTRIBUTES: &[&str] = &[
    ID, SHARED_ELEMENT, CLASS, PRESS, SWIPERIGHT, SWIPELEFT, SWIPEUP, SWIPEDOWN, DRAG_TIMELINE, LABEL, ROLE, DISABLED, COLOR_SCHEME, STATUS_BAR, HOME_BAR,
    ANIMATION, ENTER_ANIMATION, EXIT_ANIMATION, ANIMATIONEND, ANIMATIONCUE, TRANSITIONEND, ANIMATION_TIMELINE, ANIMATION_RANGE,
];

const SCROLL_ATTRIBUTES: &[&str] = &[
    ID, SHARED_ELEMENT, CLASS, PRESS, SCROLL_AXIS, SCROLL_TIMELINE, LABEL, ROLE, DISABLED, COLOR_SCHEME, STATUS_BAR, HOME_BAR,
    ANIMATION, ENTER_ANIMATION, EXIT_ANIMATION, ANIMATIONEND, ANIMATIONCUE, TRANSITIONEND, ANIMATION_TIMELINE, ANIMATION_RANGE,
];

const SPACER_ATTRIBUTES: &[&str] = &[
    ID, SHARED_ELEMENT, CLASS, PRESS, SWIPERIGHT, SWIPELEFT, SWIPEUP, SWIPEDOWN, DRAG_TIMELINE, LABEL, COLOR_SCHEME, STATUS_BAR, HOME_BAR,
    ANIMATION, ENTER_ANIMATION, EXIT_ANIMATION, ANIMATIONEND, ANIMATIONCUE, TRANSITIONEND, ANIMATION_TIMELINE, ANIMATION_RANGE,
];

const TEXT_ATTRIBUTES: &[&str] = &[
    ID, SHARED_ELEMENT, CLASS, PRESS, SWIPERIGHT, SWIPELEFT, SWIPEUP, SWIPEDOWN, DRAG_TIMELINE, CONTENT_KEY, LABEL, DISABLED, COLOR_SCHEME, STATUS_BAR, HOME_BAR,
    ANIMATION, ENTER_ANIMATION, EXIT_ANIMATION, ANIMATIONEND, ANIMATIONCUE, TRANSITIONEND, ANIMATION_TIMELINE, ANIMATION_RANGE,
];

const IMAGE_ATTRIBUTES: &[&str] = &[
    ID, SHARED_ELEMENT, CLASS, PRESS, SWIPERIGHT, SWIPELEFT, SWIPEUP, SWIPEDOWN, DRAG_TIMELINE, FIT, LABEL, DISABLED, COLOR_SCHEME, STATUS_BAR, HOME_BAR,
    ANIMATION, ENTER_ANIMATION, EXIT_ANIMATION, ANIMATIONEND, ANIMATIONCUE, TRANSITIONEND, ANIMATION_TIMELINE, ANIMATION_RANGE,
];

const SYMBOL_ATTRIBUTES: &[&str] = &[
    ID, SHARED_ELEMENT, CLASS, PRESS, SWIPERIGHT, SWIPELEFT, SWIPEUP, SWIPEDOWN, DRAG_TIMELINE, LABEL, DISABLED, COLOR_SCHEME, STATUS_BAR, HOME_BAR,
    ANIMATION, ENTER_ANIMATION, EXIT_ANIMATION, ANIMATIONEND, ANIMATIONCUE, TRANSITIONEND, ANIMATION_TIMELINE, ANIMATION_RANGE,
];

const SVG_ATTRIBUTES: &[&str] = &[
    ID, SHARED_ELEMENT, CLASS, PRESS, SWIPERIGHT, SWIPELEFT, SWIPEUP, SWIPEDOWN, DRAG_TIMELINE, VIEW_BOX, PRESERVE_ASPECT_RATIO, LABEL, DISABLED, COLOR_SCHEME, STATUS_BAR, HOME_BAR,
    ANIMATION, ENTER_ANIMATION, EXIT_ANIMATION, ANIMATIONEND, ANIMATIONCUE, TRANSITIONEND, ANIMATION_TIMELINE, ANIMATION_RANGE,
];

const VIDEO_TAG_ATTRIBUTES: &[&str] = &[
    ID, SHARED_ELEMENT, CLASS, PRESS, SWIPERIGHT, SWIPELEFT, SWIPEUP, SWIPEDOWN, DRAG_TIMELINE, FIT, POSTER, AUTOPLAY, PAUSED, MUTED, LOOP,
    VOLUME, AUDIO, PLAYBACK_RATE, CURRENT_TIME, VIDEO_ENDED, VIDEO_PAUSE, VIDEO_PLAYING, VIDEO_TIMEUPDATE,
    VIDEO_DURATIONCHANGE, LABEL, DISABLED, COLOR_SCHEME, STATUS_BAR, HOME_BAR, ANIMATION, ENTER_ANIMATION, EXIT_ANIMATION, ANIMATIONEND,
    ANIMATIONCUE, TRANSITIONEND, ANIMATION_TIMELINE, ANIMATION_RANGE,
];

const BUTTON_ATTRIBUTES: &[&str] = &[
    ID, SHARED_ELEMENT, CLASS, PRESS, SWIPERIGHT, SWIPELEFT, SWIPEUP, SWIPEDOWN, DRAG_TIMELINE, LABEL, ROLE, DISABLED, CHECKED, COLOR_SCHEME, STATUS_BAR, HOME_BAR,
    ANIMATION, ENTER_ANIMATION, EXIT_ANIMATION, ANIMATIONEND, ANIMATIONCUE, TRANSITIONEND, ANIMATION_TIMELINE, ANIMATION_RANGE,
];

const INPUT_ATTRIBUTES: &[&str] = &[
    ID, SHARED_ELEMENT, CLASS, primer_plan::property::words::VALUE, primer_plan::property::words::CHANGE, primer_plan::property::words::SUBMIT,
    PLACEHOLDER, MAXLENGTH, TYPE, AUTOFOCUS, AUTOCOMPLETE, RETURN_KEY, LABEL, DISABLED, COLOR_SCHEME, STATUS_BAR, HOME_BAR, ANIMATION, ENTER_ANIMATION, EXIT_ANIMATION,
    ANIMATIONEND, ANIMATIONCUE, TRANSITIONEND, ANIMATION_TIMELINE, ANIMATION_RANGE,
];

const CANVAS_ATTRIBUTES: &[&str] = &[
    ID, SHARED_ELEMENT, CLASS, PRESS, SWIPERIGHT, SWIPELEFT, SWIPEUP, SWIPEDOWN, DRAG_TIMELINE, LABEL, DISABLED, COLOR_SCHEME, STATUS_BAR, HOME_BAR,
    ANIMATION, ENTER_ANIMATION, EXIT_ANIMATION, ANIMATIONEND, ANIMATIONCUE, TRANSITIONEND, ANIMATION_TIMELINE, ANIMATION_RANGE,
];

const SHADER_ATTRIBUTES: &[&str] = &[
    ID, SHARED_ELEMENT, CLASS, PRESS, SWIPERIGHT, SWIPELEFT, SWIPEUP, SWIPEDOWN, DRAG_TIMELINE, LABEL, DISABLED, COLOR_SCHEME, STATUS_BAR, HOME_BAR,
    ANIMATION, ENTER_ANIMATION, EXIT_ANIMATION, ANIMATIONEND, ANIMATIONCUE, TRANSITIONEND, ANIMATION_TIMELINE, ANIMATION_RANGE,
    SHADER_GEOMETRY, SHADER_COLUMNS, SHADER_ROWS, SHADER_INSTANCES, SHADER_VERTICES,
    PAUSED, SHADER_TIME_SCALE, SHADER_FEEDBACK, SHADER_RESOLUTION_SCALE, SHADER_DEPTH,
    SHADER_DEPTH_BUFFER,
];

const MODEL3D_ATTRIBUTES: &[&str] = &[
    ID, SHARED_ELEMENT, CLASS, PRESS, SWIPERIGHT, SWIPELEFT, SWIPEUP, SWIPEDOWN, DRAG_TIMELINE, LABEL, DISABLED, COLOR_SCHEME, STATUS_BAR, HOME_BAR,
    ANIMATION, ENTER_ANIMATION, EXIT_ANIMATION, ANIMATIONEND, ANIMATIONCUE, TRANSITIONEND, ANIMATION_TIMELINE, ANIMATION_RANGE,
    MODEL3D_YAW, MODEL3D_PITCH, MODEL3D_DISTANCE, MODEL3D_FOV, MODEL3D_ORBIT,
    MODEL3D_AUTO_ROTATE, MODEL3D_ENVIRONMENT, MODEL3D_EXPOSURE, MODEL3D_TONE_MAPPING,
    MODEL3D_CLIP, MODEL3D_CLIP_TIME, PAUSED, MODEL3D_SHADOW,
];

const SCENE3D_ATTRIBUTES: &[&str] = &[
    ID, SHARED_ELEMENT, CLASS, PRESS, SWIPERIGHT, SWIPELEFT, SWIPEUP, SWIPEDOWN, DRAG_TIMELINE, LABEL, DISABLED, COLOR_SCHEME, STATUS_BAR, HOME_BAR,
    ANIMATION, ENTER_ANIMATION, EXIT_ANIMATION, ANIMATIONEND, ANIMATIONCUE, TRANSITIONEND, ANIMATION_TIMELINE, ANIMATION_RANGE,
    PAUSED, SHADER_TIME_SCALE, MODEL3D_ENVIRONMENT, MODEL3D_EXPOSURE, MODEL3D_TONE_MAPPING,
    MODEL3D_SHADOW, SHADER_RESOLUTION_SCALE, SCENE3D_REDUCE_MOTION,
];

/// Non-look tag attributes grouped by drawn view tag.
pub const TAG_ATTRIBUTES_BY_TAG: &[(&str, &[&str])] = &[
    ("column", CONTAINER_ATTRIBUTES),
    ("row", CONTAINER_ATTRIBUTES),
    ("box", CONTAINER_ATTRIBUTES),
    (STACK, CONTAINER_ATTRIBUTES),
    (SCROLL, SCROLL_ATTRIBUTES),
    (SPACER, SPACER_ATTRIBUTES),
    (TEXT, TEXT_ATTRIBUTES),
    (IMAGE, IMAGE_ATTRIBUTES),
    (SYMBOL, SYMBOL_ATTRIBUTES),
    (SVG, SVG_ATTRIBUTES),
    (VIDEO, VIDEO_TAG_ATTRIBUTES),
    (BUTTON, BUTTON_ATTRIBUTES),
    (INPUT, INPUT_ATTRIBUTES),
    (crate::library::CANVAS, CANVAS_ATTRIBUTES),
    (crate::library::SHADER, SHADER_ATTRIBUTES),
    (crate::library::MODEL3D, MODEL3D_ATTRIBUTES),
    (crate::library::SCENE3D, SCENE3D_ATTRIBUTES),
];

/// The non-look attributes accepted by `tag`, or empty if `tag` is unknown.
pub fn tag_attributes(tag: &str) -> &'static [&'static str] {
    TAG_ATTRIBUTES_BY_TAG
        .iter()
        .find(|(known, _)| *known == tag)
        .map_or(&[], |(_, attrs)| *attrs) // unmetered: fixed table
}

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

/// Every keyable property in [`KEYED`] paired with its [`KeyableValueKind`].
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
    KeyableProperty { name: BORDER_RADIUS, kind: KeyableValueKind::Length },
    KeyableProperty { name: "border-top-left-radius", kind: KeyableValueKind::Length },
    KeyableProperty { name: "border-top-right-radius", kind: KeyableValueKind::Length },
    KeyableProperty { name: "border-bottom-right-radius", kind: KeyableValueKind::Length },
    KeyableProperty { name: "border-bottom-left-radius", kind: KeyableValueKind::Length },
    KeyableProperty { name: "background-color", kind: KeyableValueKind::Color },
    KeyableProperty { name: BOX_SHADOW, kind: KeyableValueKind::Word },
    KeyableProperty { name: FILTER, kind: KeyableValueKind::Word },
    KeyableProperty { name: BACKDROP_FILTER, kind: KeyableValueKind::Word },
    KeyableProperty { name: "border-color", kind: KeyableValueKind::Color },
    KeyableProperty { name: "border-top-color", kind: KeyableValueKind::Color },
    KeyableProperty { name: "border-right-color", kind: KeyableValueKind::Color },
    KeyableProperty { name: "border-bottom-color", kind: KeyableValueKind::Color },
    KeyableProperty { name: "border-left-color", kind: KeyableValueKind::Color },
    KeyableProperty { name: TRANSLATE, kind: KeyableValueKind::Length },
    KeyableProperty { name: ROTATE, kind: KeyableValueKind::Angle },
    KeyableProperty { name: SCALE, kind: KeyableValueKind::Number },
    KeyableProperty { name: FONT_SIZE, kind: KeyableValueKind::Length },
    KeyableProperty { name: "letter-spacing", kind: KeyableValueKind::Length },
    KeyableProperty { name: TEXT_DECORATION, kind: KeyableValueKind::Word },
    KeyableProperty { name: "fill", kind: KeyableValueKind::Color },
    KeyableProperty { name: "stroke", kind: KeyableValueKind::Color },
    KeyableProperty { name: "stroke-width", kind: KeyableValueKind::Number },
    KeyableProperty { name: "stroke-dasharray", kind: KeyableValueKind::Length },
    KeyableProperty { name: "stroke-dashoffset", kind: KeyableValueKind::Number },
    KeyableProperty { name: "trim-start", kind: KeyableValueKind::Number },
    KeyableProperty { name: "trim-end", kind: KeyableValueKind::Number },
    KeyableProperty { name: "trim-offset", kind: KeyableValueKind::Number },
    KeyableProperty { name: VISIBILITY, kind: KeyableValueKind::Word },
    KeyableProperty { name: PATH_DATA, kind: KeyableValueKind::Path },
];

/// Whether `tag` (a drawn view tag or an inline SVG part tag) can key
/// `property` inside a `keyframes` block.
pub fn keyable_applies(tag: &str, property: &str) -> bool {
    if !KEYED.contains(&property) {
        return false;
    }
    if SVG_PARTS.contains(&tag) {
        if property == PATH_DATA {
            return tag == "path";
        }
        return property == "opacity" || PART_KEYED.contains(&property);
    }
    if tag == SVG {
        if property == PATH_DATA {
            return false;
        }
        if PART_PAINT_KEYED.contains(&property) {
            return true;
        }
        return look_applies(tag, property);
    }
    if property == PATH_DATA || PART_PAINT_KEYED.contains(&property) {
        return false;
    }
    look_applies(tag, property)
}

/// Every keyable property accepted on `tag`, in [`KEYABLE_PROPERTIES`] order.
pub fn keyable_properties(tag: &str) -> Vec<KeyableProperty> {
    KEYABLE_PROPERTIES
        .iter()
        .copied()
        .filter(|prop| keyable_applies(tag, prop.name))
        .collect()
}

/// The tag name of a `video` element (`"video"`), and the map and write
/// property name for the quoted file written after its tag (`"file"`).
pub const VIDEO_TAG: &str = VIDEO;
pub const VIDEO_FILE: &str = "file";

/// The own attributes a `video` element takes besides its source and
/// [`LOOK`] properties.
pub const VIDEO_ATTRIBUTES: &[&str] = &[POSTER, FIT, AUTOPLAY, PAUSED, MUTED, LOOP, VOLUME, AUDIO, PLAYBACK_RATE, CURRENT_TIME];

/// The word of a block's named point in time, `450ms cue="in_jar"`, as a
/// literal a `concat!` can take: what [`CUE`] is, and what the refusals'
/// fixed texts are written with, written here once (Levi's 12-04
/// decision on markers; the word his, 12-05).
#[doc(hidden)]
#[macro_export]
macro_rules! cue_word {
    () => {
        "cue"
    };
}

/// The word of the attribute that names the action an element runs at
/// its block's cue, `animationcue=add_ten`, as a literal a `concat!` can
/// take: what [`ANIMATIONCUE`] is, decided with [`cue_word`].
#[doc(hidden)]
#[macro_export]
macro_rules! animation_cue_word {
    () => {
        "animationcue"
    };
}

/// The parts a style holds, each written `:` and its name.
pub(crate) const STYLE_PARTS: &[&str] = &[DISABLED, CHECKED, ACTIVE];

/// The style properties a component used in a view takes where it has no
/// prop of that name: where it is placed in what holds it, its sizes and
/// their limits, margins, flex, `align-self`, `aspect-ratio` and pins.
/// How it looks is its own view's.
pub(crate) const USE_PLACEMENT: &[&str] = &[
    "width", "height", "min-width", "min-height", "max-width", "max-height", "margin", "margin-top", "margin-right", "margin-bottom", "margin-left", "flex",
    "flex-grow", "flex-shrink", "flex-basis", "align-self", "aspect-ratio", "top", "right", "bottom", "left",
];

/// Whether `name` is an attribute an element takes, or an event the
/// language names: a word a use of a component takes only as a prop of that name,
/// or as where it is placed ([`USE_PLACEMENT`]).
pub(crate) fn attribute_word(name: &str) -> bool {
    TAG_ATTRIBUTES.contains(&name)
        || INPUT_EVENTS.contains(&name)
        || VIDEO_EVENTS.contains(&name)
        || OTHER_EVENTS.contains(&name)
        || STYLE_PROPERTIES.contains(&name)
        || name == CONTENT_KEY // unmetered: fixed lists of words
}

/// What a style property takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Takes {
    /// A length: a number of points, or a percent of its container.
    Length(Sign),
    /// A number of points.
    Points(Sign),
    /// One to four lengths, the sides in the order top, right, bottom,
    /// left as in CSS, quoted when there are more than one.
    Sides(Sign),
    /// One to four border widths in points, at least 0, in the order top,
    /// right, bottom, left as in CSS, quoted when there are more than one.
    BorderWidths,
    /// One to four border colors in the order top, right, bottom, left as
    /// in CSS, quoted when there are more than one.
    BorderColors,
    /// One to four border style words ([`BORDER_STYLES`]) in the order top,
    /// right, bottom, left as in CSS, in quotes.
    BorderStyles,
    /// A number with no unit, at least 0: a share of the space left over.
    Share,
    /// A number with no unit from 0 to 1, held there as CSS holds it: how
    /// much of an element shows.
    Fraction,
    /// A color: a token of the theme in quotes, or `#` and its hex digits.
    Color,
    /// One of these words, in quotes.
    Keyword(&'static [&'static str]),
    /// A weight of type: a number from 1 to 1000. These words, CSS's names
    /// of two weights, are refused with their number.
    Weight(&'static [&'static str]),
    /// The name of a font declared with `font`, in quotes.
    Family,
    /// One of the phone's text styles ([`TEXT_STYLES`]), written out.
    TextStyle,
    /// A text's size: a number of points, at least 0, or one of the
    /// phone's text styles ([`TEXT_STYLES`]), written out, for its size.
    TextSize,
    /// `translate`: one or two numbers of points, across and then down;
    /// one alone is across, and down is 0, as CSS reads it.
    Translate,
    /// `scale`: one or two numbers or percents, across and then down; one
    /// alone is both, as CSS reads it.
    Scale,
    /// `rotate`: an angle, a number of degrees or one with a unit of
    /// CSS's.
    Angle,
    /// `background-image`: one `linear-gradient(...)` or
    /// `radial-gradient(...)`, in quotes, each stop's color as [`Takes::Color`]
    /// takes it.
    Gradient,
    /// `transition`: CSS's shorthand in quotes, each property it eases
    /// with a duration, a curve and a delay ([`TRANSITION`]).
    Transition,
    /// `box-shadow`: one outer shadow (two to four lengths and a color) or
    /// `none`, in quotes.
    Shadow,
    /// `filter`: CSS element filter chain (`blur`, `drop-shadow`, color matrices)
    /// or `none`, in quotes.
    Filter,
    /// `backdrop-filter`: CSS backdrop filter chain (`blur`, `saturate`,
    /// `brightness`, `contrast`) or `none`, in quotes.
    BackdropFilter,
}

/// Whether a property's lengths go below 0, as CSS has it: a margin
/// pulls its box in and a letter spacing draws letters closer, and every
/// other length is a size, which CSS takes no value below 0 for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sign {
    AtLeastZero,
    Any,
}

/// The longhands of a four-part box property (`padding`, `margin`,
/// `border-width`, `border-color`, `border-style`, `border-radius`), in CSS's
/// order (top, right, bottom, left for sides; top-left, top-right,
/// bottom-right, bottom-left for corners): each sets one side or corner.
pub(crate) fn longhands(name: &str) -> Option<[&'static str; 4]> {
    match name {
        "padding" => Some(["padding-top", "padding-right", "padding-bottom", "padding-left"]),
        "margin" => Some(["margin-top", "margin-right", "margin-bottom", "margin-left"]),
        "border-width" => Some(BORDER_WIDTH_SIDES),
        "border-color" => Some(BORDER_COLOR_SIDES),
        "border-style" => Some(BORDER_STYLE_SIDES),
        BORDER_RADIUS => Some(BORDER_RADIUS_CORNERS),
        _ => None,
    }
}

/// What the style property `name` takes, when a view's look is written
/// with it ([`LOOK`]).
pub(crate) fn takes(name: &str) -> Option<Takes> {
    LOOK.iter().find(|(property, _)| *property == name).map(|(_, takes)| *takes) // unmetered: a fixed table
}

/// The lightest and heaviest weight of type a number gives.
pub(crate) const WEIGHTS: (f64, f64) = (1.0, 1000.0);

/// The units of CSS a length is written with that mean a point: `24px` is
/// `24`.
pub(crate) const POINT_UNITS: &[&str] = &["px", "pt", "dp"];

/// The units of CSS that are a share of a font's size, which a length
/// here never is: `1.5em` is refused with `1.5rem` as what a length that
/// follows the text size is.
pub(crate) const FONT_UNITS: &[&str] = &["em", "ex", "ch"];

/// What a source file's name ends in. A `use` leaves it out.
pub(crate) const SOURCE_EXTENSION: &str = ".pr";

/// What a Luau drawing script file's name ends in.
pub(crate) const SCRIPT_EXTENSION: &str = ".luau";

/// What a WGSL shader file's name ends in.
pub(crate) const SHADER_EXTENSION: &str = ".wgsl";

/// Declarative shader tag attributes (`shader`, `shader-effect`, `shader-paint`).
pub(crate) const SHADER_GEOMETRY: &str = "geometry";
pub(crate) const SHADER_COLUMNS: &str = "columns";
pub(crate) const SHADER_ROWS: &str = "rows";
pub(crate) const SHADER_INSTANCES: &str = "instances";
pub(crate) const SHADER_VERTICES: &str = "vertices";
pub(crate) const SHADER_TIME_SCALE: &str = "time-scale";
pub(crate) const SHADER_FEEDBACK: &str = "feedback";
pub(crate) const SHADER_DEPTH: &str = "depth";
pub(crate) const SHADER_DEPTH_BUFFER: &str = "depth-buffer";
pub(crate) const SHADER_RESOLUTION_SCALE: &str = "resolution-scale";
pub(crate) const SHADER_ENABLED: &str = "enabled";
pub(crate) const SHADER_PAD: &str = "pad";
pub(crate) const SHADER_MAX_SAMPLE_OFFSET: &str = "max-sample-offset";
pub(crate) const SHADER_TARGET: &str = "target";

/// Native 3D model tag attributes (`model3d`).
pub(crate) const MODEL3D_YAW: &str = "yaw";
pub(crate) const MODEL3D_PITCH: &str = "pitch";
pub(crate) const MODEL3D_DISTANCE: &str = "distance";
pub(crate) const MODEL3D_FOV: &str = "fov";
pub(crate) const MODEL3D_ORBIT: &str = "orbit";
pub(crate) const MODEL3D_AUTO_ROTATE: &str = "auto-rotate";
pub(crate) const MODEL3D_ENVIRONMENT: &str = "environment";
pub(crate) const MODEL3D_EXPOSURE: &str = "exposure";
pub(crate) const MODEL3D_TONE_MAPPING: &str = "tone-mapping";
pub(crate) const MODEL3D_CLIP: &str = "clip";
pub(crate) const MODEL3D_CLIP_TIME: &str = "clip-time";
pub(crate) const MODEL3D_SHADOW: &str = "shadow";

/// Procedural 3D scene tag attributes (`scene3d`, alongside shared `paused`,
/// `time-scale`, `environment`, `exposure`, `tone-mapping`, `shadow`, and
/// `resolution-scale`).
pub(crate) const SCENE3D_REDUCE_MOTION: &str = "reduce-motion";

/// What a test file's name ends in: a file of the Experience that holds
/// its tests and nothing else, `main.test.pr` beside `main.pr`.
pub(crate) const TEST_FILE_EXTENSION: &str = ".test.pr";

/// Whether `path` names a test file by its ending, written with `.pr` or
/// without it, as a `use` writes a path.
pub(crate) fn is_test_file(path: &str) -> bool {
    let stem = path.strip_suffix(SOURCE_EXTENSION).unwrap_or(path);
    let ending = TEST_FILE_EXTENSION.strip_suffix(SOURCE_EXTENSION).unwrap_or(TEST_FILE_EXTENSION);
    stem.ends_with(ending)
}

/// `text` as quoted text that reads back as exactly `text`, quotes and
/// all: `\`, a new line and `"` written with [`ESCAPES`], and `$` before
/// `{`, which would otherwise start what quoted text refuses. `None` for
/// text that holds the character numbered 0, which no text holds.
pub fn quoted(text: &str) -> Option<String> {
    if text.contains('\0') {
        return None;
    }
    let mut out = String::with_capacity(text.len().saturating_add(2));
    out.push(QUOTE);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() { // unmetered: a path, at most `MAX_PATH_BYTES` long
        let template = c == TEMPLATE_VALUE && chars.peek() == Some(&TEMPLATE_VALUE_OPEN);
        let escaped = matches!(c, '\n' | QUOTE | ESCAPE) || template;
        match ESCAPES.iter().find(|(_, means)| *means == c).filter(|_| escaped) { // unmetered: the escapes, a fixed table
            Some((written, _)) => {
                out.push(ESCAPE);
                out.push(*written);
            }
            None => out.push(c),
        }
    }
    out.push(QUOTE);
    Some(out)
}

/// `a`, `b` or `c`, for a message.
pub(crate) fn either(words: &[&str]) -> String {
    let quoted: Vec<String> = words.iter().map(|word| format!("`{word}`")).collect();
    match quoted.split_last() {
        None => String::new(),
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} or {last}", rest.join(", ")),
    }
}

/// An attribute whose value is one of a few words, quoted: `fit="cover"`.
/// Where it is written is the checker's: the tags that take it, or the
/// row of the stack.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Worded {
    /// The attribute's name: `fit`.
    pub(crate) name: &'static str,
    /// The words it takes, in their order.
    pub(crate) words: &'static [&'static str],
}

impl Worded {
    /// The place of `word` among its words, when it is one of them.
    pub(crate) fn position(&self, word: &str) -> Option<usize> {
        self.words.iter().position(|known| *known == word) // unmetered: a fixed list of words
    }

    /// Its words, each quoted, the last after `joined`: `"cover", "contain"
    /// and "fill"`.
    pub(crate) fn listed(&self, joined: &str) -> String {
        let quoted: Vec<String> = self.words.iter().map(|word| format!("{QUOTE}{word}{QUOTE}")).collect(); // unmetered: a fixed list of words
        match quoted.split_last() {
            None => String::new(),
            Some((last, [])) => last.clone(),
            Some((last, rest)) => format!("{} {joined} {last}", rest.join(", ")),
        }
    }

    /// The attribute written with `word` quoted: `fit="cover"`.
    pub(crate) fn written(&self, word: &str) -> String {
        format!("{}={QUOTE}{word}{QUOTE}", self.name)
    }

    /// The attribute written with its first word: `fit="cover"`.
    pub(crate) fn example(&self) -> String {
        self.written(self.words.first().copied().unwrap_or_default())
    }
}

/// `role=`: what an element is to a screen reader. A set of the roles an
/// element may be holds each by its place here.
pub(crate) const ROLE_WORDS: Worded = Worded { name: ROLE, words: &["image", "group", "radiogroup", BUTTON, RADIO] };

/// `presentation=`: how a row of the stack shows its component.
pub(crate) const PRESENTATION_WORDS: Worded = Worded { name: PRESENTATION, words: &[PUSH, SHEET, COVER, FADE, NONE, CUSTOM] };

/// `detent=`: the heights a sheet's row rests at, as words; a height is
/// also a number of points or a percent, and several are one quoted text.
pub(crate) const DETENT_WORDS: Worded = Worded { name: DETENT, words: &[MEDIUM, LARGE, FIT_CONTENT] };

/// `fit=`: how an `image`'s picture fills its box.
pub(crate) const FIT_WORDS: Worded = Worded { name: FIT, words: &[COVER, CONTAIN, FILL] };

/// `color-scheme=`: the scheme an element and what it holds is drawn in.
pub(crate) const COLOR_SCHEME_WORDS: Worded = Worded { name: COLOR_SCHEME, words: &[LIGHT, DARK] };

const STATUS_BAR_APPEARANCES: [&str; 4] = {
    let all = primer_plan::StatusBarAppearance::ALL;
    [all[0].as_str(), all[1].as_str(), all[2].as_str(), all[3].as_str()]
};

/// `status-bar=`: device status bar appearance on a component's root element.
pub(crate) const STATUS_BAR_WORDS: Worded = Worded { name: STATUS_BAR, words: &STATUS_BAR_APPEARANCES };

const HOME_BAR_APPEARANCES: [&str; 4] = {
    let all = primer_plan::HomeBarAppearance::ALL;
    [all[0].as_str(), all[1].as_str(), all[2].as_str(), all[3].as_str()]
};

/// `home-bar=`: device home/navigation bar appearance on a component's root element.
pub(crate) const HOME_BAR_WORDS: Worded = Worded { name: HOME_BAR, words: &HOME_BAR_APPEARANCES };

/// The words an `input`'s `type=` takes, as [`primer_plan::field::InputKind`]
/// names its kinds, in their order.
const INPUT_KINDS: [&str; 7] = {
    let all = primer_plan::field::InputKind::ALL;
    [all[0].as_str(), all[1].as_str(), all[2].as_str(), all[3].as_str(), all[4].as_str(), all[5].as_str(), all[6].as_str()]
};

/// `type=` on an `input`: the keyboard it asks for.
pub(crate) const TYPE_WORDS: Worded = Worded { name: TYPE, words: &INPUT_KINDS };

/// The words an `input`'s `autocomplete=` takes, in [`primer_plan::field::InputAutocomplete::AUTHORED`] order.
const INPUT_AUTOCOMPLETES: [&str; 11] = {
    let all = primer_plan::field::InputAutocomplete::AUTHORED;
    [
        all[0].as_str(),
        all[1].as_str(),
        all[2].as_str(),
        all[3].as_str(),
        all[4].as_str(),
        all[5].as_str(),
        all[6].as_str(),
        all[7].as_str(),
        all[8].as_str(),
        all[9].as_str(),
        all[10].as_str(),
    ]
};

/// `autocomplete=` on an `input`: the autofill hint it asks the keyboard for.
pub(crate) const AUTOCOMPLETE_WORDS: Worded = Worded { name: AUTOCOMPLETE, words: &INPUT_AUTOCOMPLETES };

/// The words an `input`'s `return-key=` takes, in [`primer_plan::field::InputReturnKey`] order.
const INPUT_RETURN_KEYS: [&str; 7] = {
    let all = primer_plan::field::InputReturnKey::ALL;
    [all[0].as_str(), all[1].as_str(), all[2].as_str(), all[3].as_str(), all[4].as_str(), all[5].as_str(), all[6].as_str()]
};

/// `return-key=` on an `input`: the action key it asks the keyboard for.
pub(crate) const RETURN_KEY_WORDS: Worded = Worded { name: RETURN_KEY, words: &INPUT_RETURN_KEYS };

/// The words `appearance=` takes, as [`primer_plan::field::Appearance`]
/// names them, in order.
const APPEARANCES: [&str; 2] = {
    let all = primer_plan::field::Appearance::ALL;
    [all[0].as_str(), all[1].as_str()]
};

/// `appearance=` on a control (`input`, `button`, `toggle`, `slider`, `select`).
pub(crate) const APPEARANCE_WORDS: Worded = Worded { name: APPEARANCE, words: &APPEARANCES };

/// `format="email"`: an email address.
pub(crate) const EMAIL: &str = "email";

/// `format="url"`: a web address.
pub(crate) const URL: &str = "url";

/// `format="tel"`: a phone number.
pub(crate) const TEL: &str = "tel";

/// `format=` after a text field's type: the form the text takes, in the
/// order of [`primer_plan::Format`].
pub(crate) const FORMAT_WORDS: Worded = Worded { name: FORMAT, words: &[EMAIL, URL, TEL] };

/// Every attribute whose value is one of a few quoted words.
#[cfg(test)]
pub(crate) const WORDED: [Worded; 12] = [
    ROLE_WORDS,
    PRESENTATION_WORDS,
    DETENT_WORDS,
    FIT_WORDS,
    COLOR_SCHEME_WORDS,
    STATUS_BAR_WORDS,
    HOME_BAR_WORDS,
    TYPE_WORDS,
    AUTOCOMPLETE_WORDS,
    RETURN_KEY_WORDS,
    APPEARANCE_WORDS,
    FORMAT_WORDS,
];

/// Where a word is written. A word written in two places has a row for
/// each, saying what it does in that place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Place {
    /// A line at the top of a file: `use`, `component`, `fn`.
    Top,
    /// A line inside a component: `state`, `action`, `routes`.
    Component,
    /// A line of the root that no other component may hold: `on`.
    Root,
    /// A task's line after its name, and the schedule beneath it.
    Task,
    /// The line beneath an `on` line: the action, alone or in `once`.
    Hearing,
    /// A line of an action. What a task's schedule runs is read as one too.
    Action,
    /// A value: a derive's, a condition, what a call is handed.
    Value,
    /// A type: `number`, `option<string>`.
    Type,
    /// After a shape's field's type: its rules, `required`, `min=1`.
    Field,
    /// The signature of what a host answers or performs: a `resource`, a
    /// `send`, a `fn` with no body.
    Signature,
    /// The first word of a line of a view that is an element.
    Tag,
    /// A line of a view that is not an element: an `if` or an `else`, which
    /// holds the elements beneath it.
    View,
    /// The name of an attribute of an element: `id="title"`.
    Attribute,
    /// A line of a `style`.
    Style,
    /// A line of a `theme`.
    Theme,
    /// A line of an `animator`, and the settings written on it.
    Animator,
    /// A step of a test.
    Step,
    /// Between two values, or before one.
    Operator,
    /// A mark that shapes a line.
    Mark,
    /// Straight after a whole number: `7d`.
    Unit,
}

impl Place {
    /// Its name in plain words.
    pub fn name(self) -> &'static str {
        match self {
            Self::Top => "the top of a file",
            Self::Component => "inside a component",
            Self::Root => "a line of the root",
            Self::Task => "a task",
            Self::Hearing => "the line beneath `on`",
            Self::Action => "a line of an action",
            Self::Value => "a value",
            Self::Type => "a type",
            Self::Field => "a shape's field, after its type",
            Self::Signature => "a library's signature",
            Self::Tag => "a tag of a view",
            Self::View => "a line of a view that is not an element",
            Self::Attribute => "an attribute",
            Self::Style => "a line of a style",
            Self::Theme => "a line of a theme",
            Self::Animator => "a line of an `animator`",
            Self::Step => "a step of a test",
            Self::Operator => "an operator",
            Self::Mark => "a mark",
            Self::Unit => "a unit of time",
        }
    }
}

/// A whole program: its files, each path as handed to the compiler, and
/// the root, the file whose first component is the program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Program {
    pub files: &'static [File],
    pub root: &'static str,
    /// The folder's other files, handed in beside its files
    /// ([`crate::Asset`]): the pictures its `image`s show.
    pub assets: &'static [crate::Asset<'static>],
    /// The drawings handed in beside them ([`crate::Drawing`]): the icons
    /// its `symbol`s draw.
    pub drawings: &'static [crate::Drawing<'static>],
}

/// A word of Nux an author writes, in one place it is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Word {
    /// Its spelling.
    pub text: &'static str,
    pub place: Place,
    /// What it does there, in one sentence, in the language's own words.
    pub says: &'static str,
    /// A program that compiles, with the word written in that place.
    pub example: Program,
}

/// Every word of Nux an author writes that the compiler gives a meaning,
/// one row for each place it is written, collected from `src/words/groups/*.rs`.
pub fn all() -> &'static [Word] {
    &flatten::TABLE
}

/// One row of a group's `WORDS` table.
pub(crate) const fn word(text: &'static str, place: Place, says: &'static str, example: Program) -> Word {
    Word { text, place, says, example }
}

mod flatten {
    #![allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]

    use super::{Place, Program, Takes, Word, groups, looks};

    const EMPTY_WORD: Word = Word {
        text: "",
        place: Place::Top,
        says: "",
        example: Program { files: &[], root: "", assets: &[], drawings: &[] },
    };

    const fn comes_before(a: Option<u32>, b: Option<u32>) -> bool {
        match (a, b) {
            (Some(x), Some(y)) => x < y,
            (Some(_), None) => true,
            (None, _) => false,
        }
    }

    const fn count_words(entries: &[(Option<u32>, &[Word])]) -> usize {
        let mut total = 0;
        let mut i = 0;
        while i < entries.len() {
            total += entries[i].1.len();
            i += 1;
        }
        total
    }

    const fn count_looks(entries: &[(Option<u32>, &[(&str, Takes)])]) -> usize {
        let mut total = 0;
        let mut i = 0;
        while i < entries.len() {
            total += entries[i].1.len();
            i += 1;
        }
        total
    }

    const fn count_strs(slices: &[&[&str]]) -> usize {
        let mut total = 0;
        let mut i = 0;
        while i < slices.len() {
            total += slices[i].len();
            i += 1;
        }
        total
    }

    const WORD_ORDER: [usize; groups::WORD_ENTRIES.len()] = {
        let mut indices = [0usize; groups::WORD_ENTRIES.len()];
        let mut init = 0;
        while init < indices.len() {
            indices[init] = init;
            init += 1;
        }
        let mut i = 1;
        while i < indices.len() {
            let index = indices[i];
            let key = groups::WORD_ENTRIES[index].0;
            let mut j = i;
            while j > 0 && comes_before(key, groups::WORD_ENTRIES[indices[j - 1]].0) {
                indices[j] = indices[j - 1];
                j -= 1;
            }
            indices[j] = index;
            i += 1;
        }
        indices
    };

    const WORD_COUNT: usize = count_words(groups::WORD_ENTRIES);
    pub(super) const TABLE: [Word; WORD_COUNT] = {
        let mut out = [EMPTY_WORD; WORD_COUNT];
        let mut pos = 0;
        let mut i = 0;
        while i < WORD_ORDER.len() {
            let slice = groups::WORD_ENTRIES[WORD_ORDER[i]].1;
            let mut j = 0;
            while j < slice.len() {
                out[pos] = slice[j];
                pos += 1;
                j += 1;
            }
            i += 1;
        }
        out
    };

    const LOOK_ORDER: [usize; looks::LOOK_ENTRIES.len()] = {
        let mut indices = [0usize; looks::LOOK_ENTRIES.len()];
        let mut init = 0;
        while init < indices.len() {
            indices[init] = init;
            init += 1;
        }
        let mut i = 1;
        while i < indices.len() {
            let index = indices[i];
            let key = looks::LOOK_ENTRIES[index].0;
            let mut j = i;
            while j > 0 && comes_before(key, looks::LOOK_ENTRIES[indices[j - 1]].0) {
                indices[j] = indices[j - 1];
                j -= 1;
            }
            indices[j] = index;
            i += 1;
        }
        indices
    };

    const LOOK_COUNT: usize = count_looks(looks::LOOK_ENTRIES);
    pub(super) const LOOK: [(&'static str, Takes); LOOK_COUNT] = {
        let mut out = [("", Takes::Share); LOOK_COUNT];
        let mut pos = 0;
        let mut i = 0;
        while i < LOOK_ORDER.len() {
            let slice = looks::LOOK_ENTRIES[LOOK_ORDER[i]].1;
            let mut j = 0;
            while j < slice.len() {
                out[pos] = slice[j];
                pos += 1;
                j += 1;
            }
            i += 1;
        }
        out
    };

    const TAG_ATTR_COUNT: usize = count_strs(groups::TAG_ATTRIBUTE_SLICES);
    pub(super) const TAG_ATTRIBUTES: [&'static str; TAG_ATTR_COUNT] = {
        let mut out = [""; TAG_ATTR_COUNT];
        let mut pos = 0;
        let mut i = 0;
        while i < groups::TAG_ATTRIBUTE_SLICES.len() {
            let slice = groups::TAG_ATTRIBUTE_SLICES[i];
            let mut j = 0;
            while j < slice.len() {
                out[pos] = slice[j];
                pos += 1;
                j += 1;
            }
            i += 1;
        }
        out
    };

    const STYLE_PROP_COUNT: usize = LOOK_COUNT + count_strs(looks::EXTRA_STYLE_SLICES);
    pub(super) const STYLE_PROPERTIES: [&'static str; STYLE_PROP_COUNT] = {
        let mut out = [""; STYLE_PROP_COUNT];
        let mut pos = 0;
        let mut i = 0;
        while i < LOOK_COUNT {
            out[pos] = LOOK[i].0;
            pos += 1;
            i += 1;
        }
        let mut k = 0;
        while k < looks::EXTRA_STYLE_SLICES.len() {
            let slice = looks::EXTRA_STYLE_SLICES[k];
            let mut j = 0;
            while j < slice.len() {
                out[pos] = slice[j];
                pos += 1;
                j += 1;
            }
            k += 1;
        }
        out
    };
}
