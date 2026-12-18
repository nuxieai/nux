#[allow(unused_imports)]
use primer_plan::property::words::{CHANGE, ITALIC, SUBMIT, VALUE};
#[allow(unused_imports)]
use crate::syntax::{Operator, Side, Unit};
#[allow(unused_imports)]
use super::super::*;
#[allow(unused_imports)]
use super::super::examples::*;

pub(crate) const ORDER: u32 = 16;

/// `:active`: the part of a style that gives an element's look while pressed.
pub(crate) const ACTIVE: &str = "active";

/// `-primer-press-scale`: a multiplier on an element's shown scale while pressed,
/// written inside a style's `:active` part.
pub const PRESS_SCALE: &str = "-primer-press-scale";

/// The properties accepted inside a style's `:active` part.
pub(crate) const ACTIVE_PROPERTIES: &[&str] = &["background-color", "opacity", PRESS_SCALE];

/// The internal properties placed on an element from its style's `:active`
/// part, never written directly: each lands in its `LayoutCssStyle` key.
pub(crate) const ACTIVE_BACKGROUND_COLOR: &str = "active-background-color";
pub(crate) const ACTIVE_OPACITY: &str = "active-opacity";
pub(crate) const ACTIVE_PRESS_SCALE: &str = "active-press-scale";
pub(crate) const ACTIVE_KEYS: [&str; 3] = [ACTIVE_BACKGROUND_COLOR, ACTIVE_OPACITY, ACTIVE_PRESS_SCALE];

pub(crate) const WORDS: &[Word] = &[
    word(DISABLED, Place::Style, "After `:`, starts the part of a style that is its element's look while that element's `disabled` is true.", PLANS),
    word(CHECKED, Place::Style, "After `:`, starts the part of a style that is its element's look while that element's `checked` is true.", PLANS),
    word(
        ACTIVE,
        Place::Style,
        "After `:`, starts a style's pressed look; takes `background-color`, `opacity` and `-primer-press-scale`.",
        ACTIVE_LOOK,
    ),
    word(
        PRESS_SCALE,
        Place::Style,
        "Inside a style's `:active` part, multiplies the element's shown scale while pressed, such as `-primer-press-scale=0.97`.",
        ACTIVE_LOOK,
    ),
    word(
        PLACEHOLDER,
        Place::Style,
        "After `::`, starts the block that colors an `input`'s placeholder, `color` beneath it; with none, it is the text's color at a third.",
        FIELD,
    ),
];
