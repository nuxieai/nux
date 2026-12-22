//! The look of a view in the engine's records: how each tag lays out, and
//! the one table of the properties a view's look sets, each with the
//! records it lands in (views plan, section 9).
//!
//! **One value for each property.** Whatever form it is written in, a
//! property's value is one language value: a number (points, a share, a
//! weight), or text in the form the look is written in (`#0d1214`,
//! `center`, `50%`, `"64 24 34"`). Each record a property sets reads its
//! own part of that value through the one conversion
//! ([`ValueKind::written`]): a padding's top reads the first of its sides,
//! a width's kind reads whether it is a percent. The records and a host's
//! driver both take that conversion, so a value written out and the same
//! value worked out land as the same property value.
//!
//! **Who writes a value.** Every value a view shows with a meaning on its
//! element is written by exactly one of two: the records, when it is
//! written out, or the machine, which works it out with the language's own
//! meaning from a `bindings` row, when the component is presented and
//! whenever it changes ([`attribute`], [`content`]). The plan's rows and the
//! records both ask here, so they cannot disagree. A style chosen as the
//! view runs, and a look while disabled that `disabled=` chooses as the
//! view runs, are one value the machine works out for each property
//! ([`Worked::Look`]); a property the chosen style leaves out is its
//! initial value then ([`Property::initial`]). An element's content is a
//! `string`, which the checker holds it to, so it is always drawn: by the
//! records when it is written out, by the machine otherwise
//! ([`content`]). A text's look on an element that
//! shows no text has no record to land in, and is refused where the plan
//! is written (`style.text_only`).
//!
//! **`color` is inherited, as CSS has it.** It goes on any tag. An
//! element's color is the nearest `color` on itself or above it in its
//! component's view, else `color`'s initial value: a text with no `color`
//! of its own draws in it, and so does a border with no `border-color`
//! (CSS's `currentcolor`). Where each element's color comes from is worked
//! out once for a view ([`inks`]), and the plan's rows and the records
//! both read that answer. An element with a `color` of its own, in any
//! form, is the one writer of every text and border that follows it:
//! written out, the records write its value into each of them; worked out,
//! each is one more target of its one address. A `color` nothing draws in
//! has no meaning there ([`Writer::Unmeant`]).
//!
//! **A text with no `font-size` is `1rem`**, the person's body text size,
//! as a written `font-size="1rem"` is: the machine works it out as the view
//! runs, and it grows with the person's setting. It is never inherited:
//! `font-size` goes only on an element that shows text. One unconditional
//! binding per route (file-held and made) works out `1rem` for every text
//! of the view with no `font-size` ([`Inks::has_unsized_file`],
//! [`Inks::has_unsized_made`]), so unsized texts never depend on a
//! conditional element and stay within the binding limit however many
//! there are.
//!
//! Every type and property key is the engine's own, found by its name in
//! the engine's registry ([`Keys`]); no key is written here as a number.
//! The few values below are the engine's own enum values, each named
//! after its definition's description.

use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;

use primer_plan::{Number, Value};

pub(super) use primer_plan::property::look::{DISPLAY_BLOCK, DISPLAY_FLEX, INSET_LENGTH, LIMIT_POINTS, SIZE_PERCENT, SIZE_POINTS};
use primer_plan::property::{FilterPart, Keywords, Measure, ShadowPart, ValueKind, app_keys};
use crate::check::meter::Meter;
use crate::checked::{AttributeDecl, Content, ElementDecl, Environed, Expr, ExprKind, KeyframesDecl, Part, Scheme, Shown, TokenDecl, Ty, ViewNode};
use crate::words;

/// `boxSizing`: 1 border-box, so a size includes its padding and border.
pub(super) const BORDER_BOX: u32 = 1;
/// `Feather.spaceValue`: 1 local, so a shadow's offset moves with its box
/// as in CSS (`CSS_LAYOUT.md`, 4.1).
pub(super) const FEATHER_LOCAL: u32 = 1;
/// The `drawableFlags` bit that makes a box take a press: bit 3.
pub(super) const OPAQUE: u32 = 0b1000;
/// The size an artboard is written at, in points. The host sizes a
/// component to the space it presents it in.
pub(super) const ARTBOARD_SIZE: (f32, f32) = (390.0, 844.0);
/// The file asset an upright text with no font draws in: the host loads
/// the platform's own face into it.
pub(super) const PLATFORM_FONT: &str = "System";
/// The file asset an italic text with no font draws in: the host loads
/// the platform's own italic face into it.
pub(super) const PLATFORM_ITALIC: &str = "System Italic";
/// An image's or video's `fit`, as the engine numbers it: CSS's `object-fit`.
/// With none written the engine would resize the picture, so each is written.
pub(super) fn image_fit(fit: crate::checked::ImageFit) -> u32 {
    match fit {
        crate::checked::ImageFit::Contain => 1,
        crate::checked::ImageFit::Cover => 2,
        crate::checked::ImageFit::Fill => 7,
    }
}
/// The engine's `Video.audioPolicy` (`60010`) integer for `audio=`.
pub(super) fn video_audio_policy(policy: crate::checked::VideoAudioPolicy) -> u32 {
    match policy {
        crate::checked::VideoAudioPolicy::Ambient => primer_plan::property::look::AUDIO_POLICY_AMBIENT,
        crate::checked::VideoAudioPolicy::Duck => primer_plan::property::look::AUDIO_POLICY_DUCK,
        crate::checked::VideoAudioPolicy::Exclusive => primer_plan::property::look::AUDIO_POLICY_EXCLUSIVE,
    }
}

/// The media type a `VideoAsset` record carries, from the end of its path.
pub(super) fn video_content_type(path: &str) -> &'static str {
    let suffix = path.rsplit_once('.').map(|(_, suffix)| suffix).unwrap_or("");
    if suffix.eq_ignore_ascii_case("mov") {
        "video/quicktime"
    } else if suffix.eq_ignore_ascii_case("webm") {
        "video/webm"
    } else {
        "video/mp4"
    }
}
/// A text axis's `tag`: the four letters of its OpenType tag, big-endian.
pub(super) const WEIGHT_AXIS: u32 = u32::from_be_bytes(*b"wght");
pub(super) const OPTICAL_AXIS: u32 = u32::from_be_bytes(*b"opsz");

/// `position`: 1 relative, which holds the children of a `stack` that
/// float, and 2 absolute, a child that floats.
pub(super) const POSITION_RELATIVE: u32 = 1;
pub(super) const POSITION_ABSOLUTE: u32 = 2;
/// `zIndexKind` 1: the box's `zIndex` is a number, not `auto`.
pub(super) const Z_INDEX_NUMBER: u32 = 1;
/// A `zIndex` below every box in flow, which is 0.
pub(super) const BENEATH: f32 = -1.0;
/// `overflowY`: 0 visible, 1 clip, 2 hidden, 3 scroll, 4 auto. A box
/// whose `overflowY` is 3 is a scroll's viewport: it clips what it holds
/// and the engine moves its content box under a drag.
pub(super) const OVERFLOW_SCROLL: u32 = 3;
/// `overflowX` and `overflowY` 0, visible: a box that clips nothing.
pub(super) const OVERFLOW_VISIBLE: u32 = 0;
/// `overflowX` and `overflowY` 1, clip: an `image`'s box cuts its picture
/// at its padding box and its rounded corners, as a browser cuts what an
/// `img` shows, so a picture its `fit` makes larger than the box is
/// cropped. A clip is no scroll container: the box is laid out as before.
pub(super) const OVERFLOW_CLIP: u32 = 1;
/// A scroll constraint's `directionValue`: 0 horizontal, 1 vertical,
/// 2 both.
pub(super) const SCROLL_VERTICAL: u32 = 1;
pub(super) const SCROLL_HORIZONTAL: u32 = 0;
pub(super) const SCROLL_BOTH: u32 = 2;
/// How far a press moves, in points, before it is a drag: a press that
/// moves less stays a tap.
pub(super) const SCROLL_THRESHOLD: f32 = 10.0;
/// A scroll constraint's `physicsId`: the file's first scroll physics,
/// the one written after the backboard.
pub(super) const SCROLL_PHYSICS: u32 = 0;
/// A `DragSource`'s `axis`: `0` for `y`, `1` for `x` (`defs/nuxie/drag_source.json`).
pub(super) const DRAG_AXIS_Y: u32 = 0;
pub(super) const DRAG_AXIS_X: u32 = 1;
/// Declared travel in points on a swipe `DragSource`: matches the engine's
/// 64-point swipe commit distance
/// (`nux_runtime::drag_source::SWIPE_THRESHOLD_POINTS` in
/// `third_party/nux/crates/nux-runtime/src/drag_source.rs`), so an
/// omitted `animation-range` (`0%` to `100%` of travel) spans rest to commit.
/// Kept here rather than imported because `primer-compile` does not depend on
/// `nux-runtime` (only on `rive-compiler-core` / `nux-schema`).
pub(super) const SWIPE_TRAVEL: f32 = 64.0;
/// A scroll's content box is as wide and as tall as its viewport's content
/// box, in percent: the containing block of what the `scroll` holds, so a
/// percentage under it resolves against the viewport.
pub(super) const SCROLL_CONTENT_SIZE: f32 = 100.0;
/// A size that fills its containing block: 100%.
pub(super) const FULL_PERCENT: f32 = 100.0;

/// `ScrollConstraint` direction needed when a non-`scroll` container box
/// (`box`, `column`, `row`, `stack`, etc.) sets `overflow-x` or `overflow-y`
/// to `"scroll"` or `"auto"` (statically or dynamically). Returns `None` for
/// elements that already own their scroll container (`scroll`, `input`,
/// `select`, platform `button`), replaced media/drawables, host modules, or
/// elements whose overflow axes never scroll.
pub(super) fn overflow_scroll_direction(meter: &Meter, element: &ElementDecl) -> Option<u32> {
    if element.tag.text == "scroll"
        || element.input.is_some()
        || element.select.is_some()
        || (element.tag.text == words::BUTTON && element.is_platform_island())
        || element.picture.is_some()
        || element.picture_placeholder
        || element.picture_choices.is_some()
        || element.runtime_picture.is_some()
        || element.video.is_some()
        || element.canvas.is_some()
        || element.shader.is_some()
        || element.model3d.is_some()
        || element.scene3d.is_some()
        || element.symbol.is_some()
        || element.svg.is_some()
        || element.app.as_deref().is_some_and(|a| a.host_module_tag.is_some())
    {
        return None;
    }
    #[derive(Default, Clone, Copy)]
    struct AxisFlags {
        visible: bool,
        hidden: bool,
        scroll_or_auto: bool,
    }
    fn scan_overflow(meter: &Meter, shown: &Shown, flags: &mut AxisFlags) {
        meter.charge(1);
        match shown {
            Shown::Keyword(w) => match w.as_str() {
                "visible" => flags.visible = true,
                "hidden" => flags.hidden = true,
                "scroll" | "auto" => flags.scroll_or_auto = true,
                _ => {}
            },
            Shown::Fixed(Expr { kind: ExprKind::Text(w), .. }) => match w.as_str() {
                "visible" => flags.visible = true,
                "hidden" => flags.hidden = true,
                "scroll" | "auto" => flags.scroll_or_auto = true,
                _ => {}
            },
            Shown::Unset => flags.visible = true,
            Shown::Chosen { then, otherwise, .. } => {
                scan_overflow(meter, then, flags);
                scan_overflow(meter, otherwise, flags);
            }
            Shown::Bound(_) => {
                flags.visible = true;
                flags.hidden = true;
                flags.scroll_or_auto = true;
            }
            _ => {}
        }
    }
    let mut x = AxisFlags::default();
    let mut y = AxisFlags::default();
    let mut saw_x = false;
    let mut saw_y = false;
    for attr in meter.each(&element.attributes) {
        match attr.name.text.as_str() {
            "overflow-x" => {
                saw_x = true;
                scan_overflow(meter, &attr.value, &mut x);
                if let Some(d) = &attr.disabled {
                    scan_overflow(meter, d, &mut x);
                }
            }
            "overflow-y" => {
                saw_y = true;
                scan_overflow(meter, &attr.value, &mut y);
                if let Some(d) = &attr.disabled {
                    scan_overflow(meter, d, &mut y);
                }
            }
            _ => {}
        }
    }
    // Unspecified axes default to `visible` (or `clip` on replaced elements,
    // which already returned `None` above).
    if !saw_x {
        x.visible = true;
    }
    if !saw_y {
        y.visible = true;
    }
    // CSS Overflow 3: `hidden`, `scroll`, or `auto` on either axis promotes
    // `visible` on the other axis to `auto` (user-scrollable).
    let x_container = x.hidden || x.scroll_or_auto;
    let y_container = y.hidden || y.scroll_or_auto;
    let scroll_x = x.scroll_or_auto || (x.visible && y_container);
    let scroll_y = y.scroll_or_auto || (y.visible && x_container);
    match (scroll_x, scroll_y) {
        (true, true) => Some(SCROLL_BOTH),
        (true, false) => Some(SCROLL_HORIZONTAL),
        (false, true) => Some(SCROLL_VERTICAL),
        (false, false) => None,
    }
}

/// How a tag lays out the elements beneath it: its `display`, and for a
/// flex box its direction's word.
pub(super) fn layout(tag: &str) -> (u32, Option<&'static str>) {
    match tag {
        "row" | words::TOGGLE | words::SLIDER | words::OPTION | words::PROGRESS => (DISPLAY_FLEX, Some("row")),
        // A `stack`'s first child lays out as in a column; the rest float
        // over it ([`POSITION_ABSOLUTE`]). A `spacer` is a `box`.
        // An `input` holds its field, and over it its placeholder.
        // A `select` stacks its trigger above its dropdown menu.
        "column" | "box" | "button" | "stack" | words::SPACER | words::INPUT | words::SELECT => (DISPLAY_FLEX, Some("column")),
        // A `symbol` or an `svg` holds its drawing's box alone, centered both ways in
        // its content box whatever grows it (`flex-grow`, `flex`, a larger
        // `flex-basis`): a flex box, as no element of the view lays out
        // in it.
        words::SYMBOL | words::SVG => (DISPLAY_FLEX, None),
        _ => (DISPLAY_BLOCK, None),
    }
}

/// The record of an element that a property lands in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Record {
    /// Its box (`LayoutComponent`), whose opacity is that of all it draws.
    Element,
    /// Its layout record (`LayoutCssStyle`).
    Layout,
    /// Its layout style (`LayoutComponentStyle`), which holds its corner
    /// radii in points.
    Style,
    /// The color of the paint behind its box.
    Background,
    /// The color of its box's outer shadow fill.
    ShadowColor,
    /// The feather of its box's outer shadow fill (offsets and blur).
    ShadowFeather,
    /// The `BoxShadow` record under its shadow's feather (spread and CSS clipping).
    ShadowBox,
    /// The `BoxFilter` (`61006`) record under a box for CSS `filter` and `backdrop-filter`.
    BoxFilter,
    /// The color of the paint of its border, which a `BoxBorder` draws
    /// over the border's ring.
    BorderColor,
    /// The style of its uniform `BoxBorder` (`solid`, `dashed`, `dotted`).
    BorderStyle,
    /// The color of each side's border paint, when sides differ in color or
    /// style.
    BorderTopColor,
    BorderRightColor,
    BorderBottomColor,
    BorderLeftColor,
    /// The style of each side's `BoxBorder`, when sides differ in color or
    /// style.
    BorderTopStyle,
    BorderRightStyle,
    BorderBottomStyle,
    BorderLeftStyle,
    /// Its text (`Text`), or an `input`'s placeholder's.
    Text,
    /// An `input`'s field (`TextInput`).
    Field,
    /// Its text's style (`TextStylePaint`).
    TextStyle,
    /// Its text's CSS processing record (`TextStyleCssText`).
    TextCss,
    /// The color of its text's paint.
    TextColor,
    /// Its text's `opsz` axis: the face drawn for its size.
    Optical,
    /// Its text's `wght` axis.
    Weight,
    /// Its text's decoration (`TextStyleDecoration`), when `text-decoration`
    /// is given or keyed.
    TextDecoration,
    /// The color of an `input`'s placeholder's paint, where its
    /// `::placeholder` gives one.
    HintColor,
}

impl Record {
    /// Whether the engine's record starts at the initial value of every
    /// property of the look that sets it, so a property nothing gives needs
    /// no write there. The box, the layout record and layout style do: an
    /// opacity starts at 1, each size,
    /// side, gap and radius at 0, each kind and keyword at its
    /// first value, and the shrink at 1. A paint's color starts gray and a
    /// text's size at 12, so the records write each of those whole. The
    /// headless test that leaves out each property holds the two answers
    /// equal.
    pub(super) const fn starts_initial(self) -> bool {
        matches!(
            self,
            Record::Element
                | Record::Layout
                | Record::Style
                | Record::BorderStyle
                | Record::BorderTopStyle
                | Record::BorderRightStyle
                | Record::BorderBottomStyle
                | Record::BorderLeftStyle
                | Record::TextDecoration
                | Record::TextCss
        )
    }
}

/// One property of one record that a property sets, and the part of the
/// value it reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Aim {
    pub(crate) record: Record,
    pub(crate) key: &'static str,
    pub(crate) kind: ValueKind,
}

/// `color`'s initial value: CSS's `CanvasText`, black in a light color
/// scheme. An element with no `color` on itself or above it draws in it,
/// and a record the machine writes a color into holds it until then.
pub(super) const INITIAL_COLOR: &str = "#000000";

/// The canvas, CSS's `Canvas`: white, the pair of [`INITIAL_COLOR`]. The
/// host clears a surface presenting a component to it, and a translucent
/// root reads over it, as in Chrome.
pub(super) const CANVAS: u32 = 0xFFFF_FFFF;

/// What a property is when nothing gives it: CSS's initial value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Initial {
    /// A number.
    Number(f64),
    /// A word of the look.
    Word(&'static str),
    /// The direction its tag lays out in ([`layout`]).
    Direction,
    /// `overflow`: `clip` on `image`, `symbol` and `svg`, `visible` elsewhere.
    Overflow,
    /// The color of the element above it, as CSS inherits `color`; at the
    /// top of a view, [`INITIAL_COLOR`].
    Inherited,
    /// The element's own color, CSS's `currentcolor`.
    CurrentColor,
    /// The color of the element above it at a third: a placeholder's on a
    /// side of a `class=` choice whose style gives no `::placeholder` and
    /// no `color`, as the checker leaves it ([`crate::emit::scene::faded_written`]).
    Hint,
    /// A length in `rem`, the person's text size times this number: the
    /// tree a written `rem` gives ([`crate::checked::Calc::Rem`]), which
    /// the machine works out as the view runs. Every text of a view that
    /// leaves the property out takes the component's unconditional `1rem`
    /// sizer binding.
    Rem(f64),
}

/// One `rem` in a text's records until the machine first writes its size:
/// CSS's `medium`, the size a text's style holds as it is written, as it
/// does for a written `rem`.
const RECORD_REM: f64 = 16.0;

/// The `flex-grow` a `spacer` starts with: it takes the space left over on
/// its parent's main axis, shared equally with every other spacer there.
pub(super) const SPACER_GROW: f64 = 1.0;

/// The name of the property every text of a view that leaves it out takes
/// from the component's unconditional `1rem` sizer binding.
pub(super) const TEXT_SIZE: &str = words::FONT_SIZE;

/// A property no attribute gives: its initial value.
pub(super) static UNSET: Shown = Shown::Unset;

/// A property of a view's look.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Property {
    pub(crate) name: &'static str,
    pub(crate) aims: &'static [Aim],
    pub(super) initial: Initial,
    /// A text's look: it lands in the records of an element's text, and
    /// means nothing on an element that shows none.
    pub(crate) text: bool,
}

const fn aim(record: Record, key: &'static str, kind: ValueKind) -> Aim {
    Aim { record, key, kind }
}

const fn points(side: u8, floor: bool) -> ValueKind {
    ValueKind::Points(Measure { side, floor })
}

const fn percent(side: u8, floor: bool) -> ValueKind {
    ValueKind::Percent(Measure { side, floor })
}

const fn look(name: &'static str, aims: &'static [Aim], initial: Initial) -> Property {
    Property { name, aims, initial, text: false }
}

const fn text_look(name: &'static str, aims: &'static [Aim], initial: Initial) -> Property {
    Property { name, aims, initial, text: true }
}

/// A limit of a size, `min-*` or `max-*`: none until given, as CSS's
/// `auto` and `none` are.
const fn limit(name: &'static str, aims: &'static [Aim]) -> Property {
    Property { name, aims, initial: Initial::Word("auto"), text: false }
}

/// A pin of a child of a `stack` that floats: at no edge until given, as
/// CSS's `auto` is.
const fn pin(name: &'static str, aims: &'static [Aim]) -> Property {
    Property { name, aims, initial: Initial::Word("auto"), text: false }
}

use Record::{
    Background, BorderBottomColor, BorderBottomStyle, BorderColor, BorderLeftColor, BorderLeftStyle, BorderRightColor, BorderRightStyle, BorderStyle, BorderTopColor, BorderTopStyle, BoxFilter, Element,
    Field, HintColor, Layout, Optical, ShadowBox, ShadowColor, ShadowFeather, Style, Text, TextColor, TextCss, TextDecoration, TextStyle, Weight,
};

/// Every property of the look, and the records each sets. A length is a
/// pair of the engine's: points, and a percent of its container. A side of
/// a box reads its part of one to four, as CSS reads them (top, right,
/// bottom, left).
pub(super) const PROPERTIES: &[Property] = &[
    // Held from 0 to 1, written out ([`crate::words::Takes::Fraction`])
    // and worked out.
    look("opacity", &[aim(Element, "WorldTransformComponentBase::opacityPropertyKey", ValueKind::Fraction)], Initial::Number(1.0)),
    look(
        "width",
        &[
            aim(Layout, "LayoutCssStyleBase::widthKindPropertyKey", ValueKind::SizeKind),
            aim(Layout, "LayoutCssStyleBase::widthPropertyKey", points(0, true)),
            aim(Layout, "LayoutCssStyleBase::widthPercentPropertyKey", percent(0, true)),
        ],
        Initial::Word("auto"),
    ),
    look(
        "height",
        &[
            aim(Layout, "LayoutCssStyleBase::heightKindPropertyKey", ValueKind::SizeKind),
            aim(Layout, "LayoutCssStyleBase::heightPropertyKey", points(0, true)),
            aim(Layout, "LayoutCssStyleBase::heightPercentPropertyKey", percent(0, true)),
        ],
        Initial::Word("auto"),
    ),
    look(
        "padding-top",
        &[aim(Layout, "LayoutCssStyleBase::paddingTopPropertyKey", points(0, true)), aim(Layout, "LayoutCssStyleBase::paddingTopPercentPropertyKey", percent(0, true))],
        Initial::Number(0.0),
    ),
    look(
        "padding-right",
        &[aim(Layout, "LayoutCssStyleBase::paddingRightPropertyKey", points(0, true)), aim(Layout, "LayoutCssStyleBase::paddingRightPercentPropertyKey", percent(0, true))],
        Initial::Number(0.0),
    ),
    look(
        "padding-bottom",
        &[aim(Layout, "LayoutCssStyleBase::paddingBottomPropertyKey", points(0, true)), aim(Layout, "LayoutCssStyleBase::paddingBottomPercentPropertyKey", percent(0, true))],
        Initial::Number(0.0),
    ),
    look(
        "padding-left",
        &[aim(Layout, "LayoutCssStyleBase::paddingLeftPropertyKey", points(0, true)), aim(Layout, "LayoutCssStyleBase::paddingLeftPercentPropertyKey", percent(0, true))],
        Initial::Number(0.0),
    ),
    look(
        "margin-top",
        &[aim(Layout, "LayoutCssStyleBase::marginTopPropertyKey", points(0, false)), aim(Layout, "LayoutCssStyleBase::marginTopPercentPropertyKey", percent(0, false))],
        Initial::Number(0.0),
    ),
    look(
        "margin-right",
        &[aim(Layout, "LayoutCssStyleBase::marginRightPropertyKey", points(0, false)), aim(Layout, "LayoutCssStyleBase::marginRightPercentPropertyKey", percent(0, false))],
        Initial::Number(0.0),
    ),
    look(
        "margin-bottom",
        &[aim(Layout, "LayoutCssStyleBase::marginBottomPropertyKey", points(0, false)), aim(Layout, "LayoutCssStyleBase::marginBottomPercentPropertyKey", percent(0, false))],
        Initial::Number(0.0),
    ),
    look(
        "margin-left",
        &[aim(Layout, "LayoutCssStyleBase::marginLeftPropertyKey", points(0, false)), aim(Layout, "LayoutCssStyleBase::marginLeftPercentPropertyKey", percent(0, false))],
        Initial::Number(0.0),
    ),
    look(
        "gap",
        &[
            aim(Layout, "LayoutCssStyleBase::rowGapPropertyKey", points(0, true)),
            aim(Layout, "LayoutCssStyleBase::rowGapPercentPropertyKey", percent(0, true)),
            aim(Layout, "LayoutCssStyleBase::columnGapPropertyKey", points(0, true)),
            aim(Layout, "LayoutCssStyleBase::columnGapPercentPropertyKey", percent(0, true)),
        ],
        Initial::Number(0.0),
    ),
    look(
        "row-gap",
        &[
            aim(Layout, "LayoutCssStyleBase::rowGapPropertyKey", points(0, true)),
            aim(Layout, "LayoutCssStyleBase::rowGapPercentPropertyKey", percent(0, true)),
        ],
        Initial::Number(0.0),
    ),
    look(
        "column-gap",
        &[
            aim(Layout, "LayoutCssStyleBase::columnGapPropertyKey", points(0, true)),
            aim(Layout, "LayoutCssStyleBase::columnGapPercentPropertyKey", percent(0, true)),
        ],
        Initial::Number(0.0),
    ),
    // CSS's `flex: 1`: a grow of 1, a shrink of 1 and a basis of 0%. A
    // shorthand sets every longhand it stands for, so it holds each key of
    // `flex-grow`, `flex-shrink` and `flex-basis`, and a value one of them
    // gave elsewhere (a component's root under a use) is not left behind.
    look(
        "flex",
        &[
            aim(Layout, "LayoutCssStyleBase::flexGrowPropertyKey", ValueKind::Share),
            aim(Layout, "LayoutCssStyleBase::flexShrinkPropertyKey", ValueKind::FlexShrink),
            aim(Layout, "LayoutCssStyleBase::flexBasisKindPropertyKey", ValueKind::BasisKind),
            aim(Layout, "LayoutCssStyleBase::flexBasisPropertyKey", ValueKind::FlexBasisLength),
            aim(Layout, "LayoutCssStyleBase::flexBasisPercentPropertyKey", ValueKind::FlexBasisLength),
        ],
        Initial::Word("auto"),
    ),
    look("flex-direction", &[aim(Layout, "LayoutCssStyleBase::flexDirectionPropertyKey", ValueKind::Keyword(Keywords::Direction))], Initial::Direction),
    look("justify-content", &[aim(Layout, "LayoutCssStyleBase::justifyContentPropertyKey", ValueKind::Keyword(Keywords::Justify))], Initial::Word("normal")),
    look("align-items", &[aim(Layout, "LayoutCssStyleBase::alignItemsPropertyKey", ValueKind::Keyword(Keywords::Align))], Initial::Word("normal")),
    look("flex-wrap", &[aim(Layout, "App::flexWrap", ValueKind::Text)], Initial::Word("nowrap")),
    look("align-content", &[aim(Layout, "App::alignContent", ValueKind::Text)], Initial::Word("normal")),
    look("background-color", &[aim(Background, "SolidColorBase::colorValuePropertyKey", ValueKind::Color)], Initial::Word("#00000000")),
    // A gradient's records are its own, one stop record for each stop
    // it draws, written beside the background's paint
    // (`emit::scene`'s `gradient`): no record of the box holds it.
    look(words::BACKGROUND_IMAGE, &[], Initial::Word("none")),
    look(
        words::BOX_SHADOW,
        &[
            aim(ShadowColor, "SolidColorBase::colorValuePropertyKey", ValueKind::Shadow(ShadowPart::Color)),
            aim(ShadowFeather, "FeatherBase::offsetXPropertyKey", ValueKind::Shadow(ShadowPart::OffsetX)),
            aim(ShadowFeather, "FeatherBase::offsetYPropertyKey", ValueKind::Shadow(ShadowPart::OffsetY)),
            aim(ShadowFeather, "FeatherBase::strengthPropertyKey", ValueKind::Shadow(ShadowPart::Blur)),
            aim(ShadowBox, "BoxShadowBase::spreadPropertyKey", ValueKind::Shadow(ShadowPart::Spread)),
        ],
        Initial::Word("none"),
    ),
    look(
        "border-radius",
        &[
            aim(Style, "LayoutComponentStyleBase::cornerRadiusTLPropertyKey", points(0, true)),
            aim(Style, "LayoutComponentStyleBase::cornerRadiusTRPropertyKey", points(0, true)),
            aim(Style, "LayoutComponentStyleBase::cornerRadiusBRPropertyKey", points(0, true)),
            aim(Style, "LayoutComponentStyleBase::cornerRadiusBLPropertyKey", points(0, true)),
            aim(Layout, "LayoutCssStyleBase::radiusTopLeftPercentPropertyKey", percent(0, true)),
            aim(Layout, "LayoutCssStyleBase::radiusTopRightPercentPropertyKey", percent(0, true)),
            aim(Layout, "LayoutCssStyleBase::radiusBottomRightPercentPropertyKey", percent(0, true)),
            aim(Layout, "LayoutCssStyleBase::radiusBottomLeftPercentPropertyKey", percent(0, true)),
        ],
        Initial::Number(0.0),
    ),
    look(
        "border-top-left-radius",
        &[
            aim(Style, "LayoutComponentStyleBase::cornerRadiusTLPropertyKey", points(0, true)),
            aim(Layout, "LayoutCssStyleBase::radiusTopLeftPercentPropertyKey", percent(0, true)),
        ],
        Initial::Number(0.0),
    ),
    look(
        "border-top-right-radius",
        &[
            aim(Style, "LayoutComponentStyleBase::cornerRadiusTRPropertyKey", points(0, true)),
            aim(Layout, "LayoutCssStyleBase::radiusTopRightPercentPropertyKey", percent(0, true)),
        ],
        Initial::Number(0.0),
    ),
    look(
        "border-bottom-right-radius",
        &[
            aim(Style, "LayoutComponentStyleBase::cornerRadiusBRPropertyKey", points(0, true)),
            aim(Layout, "LayoutCssStyleBase::radiusBottomRightPercentPropertyKey", percent(0, true)),
        ],
        Initial::Number(0.0),
    ),
    look(
        "border-bottom-left-radius",
        &[
            aim(Style, "LayoutComponentStyleBase::cornerRadiusBLPropertyKey", points(0, true)),
            aim(Layout, "LayoutCssStyleBase::radiusBottomLeftPercentPropertyKey", percent(0, true)),
        ],
        Initial::Number(0.0),
    ),
    look(
        "border-width",
        &[
            aim(Layout, "LayoutCssStyleBase::borderTopPropertyKey", ValueKind::Size),
            aim(Layout, "LayoutCssStyleBase::borderRightPropertyKey", ValueKind::Size),
            aim(Layout, "LayoutCssStyleBase::borderBottomPropertyKey", ValueKind::Size),
            aim(Layout, "LayoutCssStyleBase::borderLeftPropertyKey", ValueKind::Size),
        ],
        Initial::Number(0.0),
    ),
    look("border-top-width", &[aim(Layout, "LayoutCssStyleBase::borderTopPropertyKey", ValueKind::Size)], Initial::Number(0.0)),
    look("border-right-width", &[aim(Layout, "LayoutCssStyleBase::borderRightPropertyKey", ValueKind::Size)], Initial::Number(0.0)),
    look("border-bottom-width", &[aim(Layout, "LayoutCssStyleBase::borderBottomPropertyKey", ValueKind::Size)], Initial::Number(0.0)),
    look("border-left-width", &[aim(Layout, "LayoutCssStyleBase::borderLeftPropertyKey", ValueKind::Size)], Initial::Number(0.0)),
    look("border-color", &[aim(BorderColor, "SolidColorBase::colorValuePropertyKey", ValueKind::Color)], Initial::CurrentColor),
    look("border-top-color", &[aim(BorderTopColor, "SolidColorBase::colorValuePropertyKey", ValueKind::Color)], Initial::CurrentColor),
    look("border-right-color", &[aim(BorderRightColor, "SolidColorBase::colorValuePropertyKey", ValueKind::Color)], Initial::CurrentColor),
    look("border-bottom-color", &[aim(BorderBottomColor, "SolidColorBase::colorValuePropertyKey", ValueKind::Color)], Initial::CurrentColor),
    look("border-left-color", &[aim(BorderLeftColor, "SolidColorBase::colorValuePropertyKey", ValueKind::Color)], Initial::CurrentColor),
    look("border-style", &[aim(BorderStyle, "BoxBorderBase::stylePropertyKey", ValueKind::Keyword(Keywords::BorderStyle))], Initial::Word("solid")),
    look("border-top-style", &[aim(BorderTopStyle, "BoxBorderBase::stylePropertyKey", ValueKind::Keyword(Keywords::BorderStyle))], Initial::Word("solid")),
    look("border-right-style", &[aim(BorderRightStyle, "BoxBorderBase::stylePropertyKey", ValueKind::Keyword(Keywords::BorderStyle))], Initial::Word("solid")),
    look("border-bottom-style", &[aim(BorderBottomStyle, "BoxBorderBase::stylePropertyKey", ValueKind::Keyword(Keywords::BorderStyle))], Initial::Word("solid")),
    look("border-left-style", &[aim(BorderLeftStyle, "BoxBorderBase::stylePropertyKey", ValueKind::Keyword(Keywords::BorderStyle))], Initial::Word("solid")),
    // Placed by the checker from a `::placeholder`'s `color`, never written.
    look(words::PLACEHOLDER_COLOR, &[aim(HintColor, "SolidColorBase::colorValuePropertyKey", ValueKind::Color)], Initial::Hint),
    // Placed by the checker from a style's `:active` part, never written directly.
    look(words::ACTIVE_BACKGROUND_COLOR, &[aim(Layout, "LayoutCssStyleBase::pressBackgroundColorPropertyKey", ValueKind::Color)], Initial::Word("#00000000")),
    look(words::ACTIVE_OPACITY, &[aim(Layout, "LayoutCssStyleBase::pressOpacityPropertyKey", ValueKind::Number)], Initial::Number(-1.0)),
    look(words::ACTIVE_PRESS_SCALE, &[aim(Layout, "LayoutCssStyleBase::pressScalePropertyKey", ValueKind::Number)], Initial::Number(-1.0)),
    // Placed by the checker from a style's `:hover` and `:focus-visible` parts, never written directly.
    look(words::app::HOVER_BACKGROUND_COLOR, &[aim(Layout, "App::hoverBackgroundColor", ValueKind::Color)], Initial::Word("#00000000")),
    look(words::app::HOVER_OPACITY, &[aim(Layout, "App::hoverOpacity", ValueKind::Number)], Initial::Number(-1.0)),
    look(words::app::HOVER_COLOR, &[aim(Layout, "App::hoverColor", ValueKind::Color)], Initial::Word("#00000000")),
    look(words::app::HOVER_BORDER_COLOR, &[aim(Layout, "App::hoverBorderColor", ValueKind::Color)], Initial::Word("#00000000")),
    look(words::app::FOCUS_RING_COLOR, &[aim(Layout, "App::focusRingColor", ValueKind::Color)], Initial::Word("#00000000")),
    look("color", &[aim(TextColor, "SolidColorBase::colorValuePropertyKey", ValueKind::Color)], Initial::Inherited),
    // A face with an `opsz` axis is drawn for the size, as CSS's
    // `font-optical-sizing: auto` draws it. A text with no size is `1rem`,
    // the person's body text size, and grows with it; a plain number is
    // the one size that stays.
    text_look(
        TEXT_SIZE,
        &[aim(TextStyle, "TextStyleBase::fontSizePropertyKey", ValueKind::Size), aim(Optical, "TextStyleAxisBase::axisValuePropertyKey", ValueKind::Size)],
        Initial::Rem(1.0),
    ),
    text_look(words::FONT_WEIGHT, &[aim(Weight, "TextStyleAxisBase::axisValuePropertyKey", ValueKind::Weight)], Initial::Number(primer_plan::property::words::NORMAL_WEIGHT)),
    text_look("line-height", &[aim(TextStyle, "TextStyleBase::lineHeightPropertyKey", ValueKind::LineHeight)], Initial::Word("normal")),
    text_look("letter-spacing", &[aim(TextStyle, "TextStyleBase::letterSpacingPropertyKey", ValueKind::Number)], Initial::Number(0.0)),
    text_look(
        "text-align",
        &[aim(Text, "TextBase::alignValuePropertyKey", ValueKind::Keyword(Keywords::TextAlign)), aim(Field, "TextInputBase::alignValuePropertyKey", ValueKind::Keyword(Keywords::TextAlign))],
        Initial::Word("left"),
    ),
    text_look(
        words::TEXT_DECORATION,
        &[aim(TextDecoration, "TextStyleDecorationBase::linePropertyKey", ValueKind::Keyword(Keywords::TextDecoration))],
        Initial::Word(words::NONE),
    ),
    text_look(
        words::TEXT_OVERFLOW,
        &[aim(Text, "TextBase::overflowValuePropertyKey", ValueKind::Keyword(Keywords::TextOverflow))],
        Initial::Word("clip"),
    ),
    // `wrapValue` lands before `TextStyleCssText.whiteSpace` so a dynamic
    // toggle between `"normal"` (`0`) and `"nowrap"` (`4`) updates wrapping
    // and then triggers `TextStyleCssText::set_property`, which marks the
    // text's shape and layout dirty (UNIV-5403).
    text_look(
        words::WHITE_SPACE,
        &[
            aim(Text, "TextBase::wrapValuePropertyKey", ValueKind::Keyword(Keywords::WhiteSpaceWrap)),
            aim(TextCss, "TextStyleCssTextBase::whiteSpacePropertyKey", ValueKind::Keyword(Keywords::WhiteSpace)),
        ],
        Initial::Word("normal"),
    ),
    text_look(
        words::TEXT_TRANSFORM,
        &[aim(TextCss, "TextStyleCssTextBase::textTransformPropertyKey", ValueKind::Keyword(Keywords::TextTransform))],
        Initial::Word(words::NONE),
    ),
    look(
        words::FONT_VARIANT_NUMERIC,
        &[aim(Layout, "App::fontVariantNumeric", ValueKind::Text)],
        Initial::Word("normal"),
    ),
    limit(
        "min-width",
        &[
            aim(Layout, "LayoutCssStyleBase::minWidthKindPropertyKey", ValueKind::LimitKind),
            aim(Layout, "LayoutCssStyleBase::minWidthPropertyKey", points(0, true)),
            aim(Layout, "LayoutCssStyleBase::minWidthPercentPropertyKey", percent(0, true)),
        ],
    ),
    limit(
        "min-height",
        &[
            aim(Layout, "LayoutCssStyleBase::minHeightKindPropertyKey", ValueKind::LimitKind),
            aim(Layout, "LayoutCssStyleBase::minHeightPropertyKey", points(0, true)),
            aim(Layout, "LayoutCssStyleBase::minHeightPercentPropertyKey", percent(0, true)),
        ],
    ),
    limit(
        "max-width",
        &[
            aim(Layout, "LayoutCssStyleBase::maxWidthKindPropertyKey", ValueKind::LimitKind),
            aim(Layout, "LayoutCssStyleBase::maxWidthPropertyKey", points(0, true)),
            aim(Layout, "LayoutCssStyleBase::maxWidthPercentPropertyKey", percent(0, true)),
        ],
    ),
    limit(
        "max-height",
        &[
            aim(Layout, "LayoutCssStyleBase::maxHeightKindPropertyKey", ValueKind::LimitKind),
            aim(Layout, "LayoutCssStyleBase::maxHeightPropertyKey", points(0, true)),
            aim(Layout, "LayoutCssStyleBase::maxHeightPercentPropertyKey", percent(0, true)),
        ],
    ),
    // A `spacer` starts at a grow of [`SPACER_GROW`] where it gives no
    // grow of its own ([`super::view::starts_growing`]).
    look("flex-grow", &[aim(Layout, "LayoutCssStyleBase::flexGrowPropertyKey", ValueKind::Share)], Initial::Number(0.0)),
    look("flex-shrink", &[aim(Layout, "LayoutCssStyleBase::flexShrinkPropertyKey", ValueKind::Share)], Initial::Number(1.0)),
    look(
        "flex-basis",
        &[
            aim(Layout, "LayoutCssStyleBase::flexBasisKindPropertyKey", ValueKind::SizeKind),
            aim(Layout, "LayoutCssStyleBase::flexBasisPropertyKey", points(0, true)),
            aim(Layout, "LayoutCssStyleBase::flexBasisPercentPropertyKey", percent(0, true)),
        ],
        Initial::Word("auto"),
    ),
    look("align-self", &[aim(Layout, "LayoutCssStyleBase::alignSelfPropertyKey", ValueKind::Keyword(Keywords::AlignSelf))], Initial::Word("auto")),
    // A width over a height; 0, CSS's `auto`, is none.
    look("aspect-ratio", &[aim(Layout, "LayoutCssStyleBase::aspectRatioPropertyKey", ValueKind::Share)], Initial::Number(0.0)),
    pin(
        "top",
        &[
            aim(Layout, "LayoutCssStyleBase::insetTopKindPropertyKey", ValueKind::InsetKind),
            aim(Layout, "LayoutCssStyleBase::insetTopPropertyKey", points(0, false)),
            aim(Layout, "LayoutCssStyleBase::insetTopPercentPropertyKey", percent(0, false)),
        ],
    ),
    pin(
        "right",
        &[
            aim(Layout, "LayoutCssStyleBase::insetRightKindPropertyKey", ValueKind::InsetKind),
            aim(Layout, "LayoutCssStyleBase::insetRightPropertyKey", points(0, false)),
            aim(Layout, "LayoutCssStyleBase::insetRightPercentPropertyKey", percent(0, false)),
        ],
    ),
    pin(
        "bottom",
        &[
            aim(Layout, "LayoutCssStyleBase::insetBottomKindPropertyKey", ValueKind::InsetKind),
            aim(Layout, "LayoutCssStyleBase::insetBottomPropertyKey", points(0, false)),
            aim(Layout, "LayoutCssStyleBase::insetBottomPercentPropertyKey", percent(0, false)),
        ],
    ),
    pin(
        "left",
        &[
            aim(Layout, "LayoutCssStyleBase::insetLeftKindPropertyKey", ValueKind::InsetKind),
            aim(Layout, "LayoutCssStyleBase::insetLeftPropertyKey", points(0, false)),
            aim(Layout, "LayoutCssStyleBase::insetLeftPercentPropertyKey", percent(0, false)),
        ],
    ),
    look(
        "z-index",
        &[
            aim(Layout, "LayoutCssStyleBase::zIndexKindPropertyKey", ValueKind::InsetKind),
            aim(Layout, "LayoutCssStyleBase::zIndexPropertyKey", points(0, false)),
        ],
        Initial::Word("auto"),
    ),
    // Where the box is drawn, never where it is laid out: the engine draws
    // a box's own `x` and `y` outside its turn and scale, as CSS draws
    // `translate`, `rotate` and then `scale`. The checker writes `translate`
    // and `scale` as their two numbers, across and then down, and `rotate`
    // in radians ([`crate::check`]); a box that turns or scales turns about
    // its center ([`ORIGIN`]).
    look(
        words::TRANSLATE,
        &[aim(Element, "NodeBase::xPropertyKey", points(0, false)), aim(Element, "NodeBase::yPropertyKey", points(1, false))],
        Initial::Number(0.0),
    ),
    look(words::ROTATE, &[aim(Element, "TransformComponentBase::rotationPropertyKey", ValueKind::Number)], Initial::Number(0.0)),
    look(
        words::SCALE,
        &[aim(Element, "TransformComponentBase::scaleXPropertyKey", points(0, false)), aim(Element, "TransformComponentBase::scaleYPropertyKey", points(1, false))],
        Initial::Number(1.0),
    ),
    // Inherited, as CSS has it: the scene writes each element's value,
    // its own or the one above it, into its layout record and every
    // layout record of the compiler's own beneath its box, and keys each
    // that takes a keyed value ([`super::scene`], `veil`).
    look(words::VISIBILITY, &[aim(Layout, VISIBILITY_KEY, ValueKind::Keyword(Keywords::Visibility))], Initial::Word("visible")),
    look(
        words::OVERFLOW,
        &[
            aim(Layout, "LayoutCssStyleBase::overflowXPropertyKey", ValueKind::Keyword(Keywords::Overflow)),
            aim(Layout, "LayoutCssStyleBase::overflowYPropertyKey", ValueKind::Keyword(Keywords::Overflow)),
        ],
        Initial::Overflow,
    ),
    look(
        "overflow-x",
        &[aim(Layout, "LayoutCssStyleBase::overflowXPropertyKey", ValueKind::Keyword(Keywords::Overflow))],
        Initial::Overflow,
    ),
    look(
        "overflow-y",
        &[aim(Layout, "LayoutCssStyleBase::overflowYPropertyKey", ValueKind::Keyword(Keywords::Overflow))],
        Initial::Overflow,
    ),
    look(
        "cursor",
        &[aim(Layout, "App::cursorStyle", ValueKind::Text)],
        Initial::Word("default"),
    ),
    look(
        words::FILTER,
        &[
            aim(BoxFilter, "BoxFilterBase::filterBlurPropertyKey", ValueKind::Filter(FilterPart::Blur)),
            aim(BoxFilter, "BoxFilterBase::filterBrightnessPropertyKey", ValueKind::Filter(FilterPart::Brightness)),
            aim(BoxFilter, "BoxFilterBase::filterContrastPropertyKey", ValueKind::Filter(FilterPart::Contrast)),
            aim(BoxFilter, "BoxFilterBase::filterSaturatePropertyKey", ValueKind::Filter(FilterPart::Saturate)),
            aim(BoxFilter, "BoxFilterBase::filterGrayscalePropertyKey", ValueKind::Filter(FilterPart::Grayscale)),
            aim(BoxFilter, "BoxFilterBase::filterHueRotatePropertyKey", ValueKind::Filter(FilterPart::HueRotate)),
            aim(BoxFilter, "BoxFilterBase::filterSepiaPropertyKey", ValueKind::Filter(FilterPart::Sepia)),
            aim(BoxFilter, "BoxFilterBase::filterInvertPropertyKey", ValueKind::Filter(FilterPart::Invert)),
            aim(BoxFilter, "BoxFilterBase::filterDropShadowOffsetXPropertyKey", ValueKind::Filter(FilterPart::DropShadowOffsetX)),
            aim(BoxFilter, "BoxFilterBase::filterDropShadowOffsetYPropertyKey", ValueKind::Filter(FilterPart::DropShadowOffsetY)),
            aim(BoxFilter, "BoxFilterBase::filterDropShadowBlurPropertyKey", ValueKind::Filter(FilterPart::DropShadowBlur)),
            aim(BoxFilter, "BoxFilterBase::filterDropShadowColorPropertyKey", ValueKind::Filter(FilterPart::DropShadowColor)),
        ],
        Initial::Word("none"),
    ),
    look(
        words::BACKDROP_FILTER,
        &[
            aim(BoxFilter, "BoxFilterBase::backdropBlurPropertyKey", ValueKind::Filter(FilterPart::BackdropBlur)),
            aim(BoxFilter, "BoxFilterBase::backdropBrightnessPropertyKey", ValueKind::Filter(FilterPart::BackdropBrightness)),
            aim(BoxFilter, "BoxFilterBase::backdropContrastPropertyKey", ValueKind::Filter(FilterPart::BackdropContrast)),
            aim(BoxFilter, "BoxFilterBase::backdropSaturatePropertyKey", ValueKind::Filter(FilterPart::BackdropSaturate)),
        ],
        Initial::Word("none"),
    ),
];

/// The layout record's `visibility` ([`words::VISIBILITY`]).
pub(super) const VISIBILITY_KEY: &str = "LayoutCssStyleBase::visibilityPropertyKey";

/// Where a box that gives or keys a `rotate` or a `scale` turns and scales
/// about, as a share of its laid-out size across and down: its center,
/// CSS's `transform-origin` when none is written. The engine turns a box
/// about its top left unless an origin record under it says otherwise.
pub(super) const ORIGIN: (f32, f32) = (0.5, 0.5);

/// The properties that turn or scale a box, so that it has an origin
/// ([`ORIGIN`]).
pub(super) const ABOUT_ORIGIN: [&str; 2] = [words::ROTATE, words::SCALE];

/// Reserved numeric property keys (`64000..=64099`) resolved directly by [`Keys`].
const EXTENDED_KEY_ENTRIES: &[(&str, u16)] = &[
    ("App::cursorStyle", app_keys::PROP_CURSOR_STYLE),
    ("App::fontVariantNumeric", app_keys::PROP_FONT_VARIANT_NUMERIC),
    ("App::flexWrap", app_keys::PROP_FLEX_WRAP),
    ("App::alignContent", app_keys::PROP_ALIGN_CONTENT),
    ("App::cssOverflowScroller", app_keys::PROP_CSS_OVERFLOW_SCROLLER),
    ("App::hoverBackgroundColor", app_keys::PROP_HOVER_BACKGROUND_COLOR),
    ("App::hoverOpacity", app_keys::PROP_HOVER_OPACITY),
    ("App::hoverColor", app_keys::PROP_HOVER_COLOR),
    ("App::hoverBorderColor", app_keys::PROP_HOVER_BORDER_COLOR),
    ("App::focusRingColor", app_keys::PROP_FOCUS_RING_COLOR),
];

/// The property named `name`, if the look has one.
pub(crate) fn property(name: &str) -> Option<&'static Property> {
    PROPERTIES.iter().find(|known| known.name == name) // unmetered: fixed static table
}

impl Property {
    /// The value this property has when nothing gives it, on a `tag` that
    /// `inherits` its color: `None` when the machine works it out, a color
    /// whose address writes it ([`Ink::Worked`]) or a length in `rem`
    /// ([`Initial::Rem`]). A color copied is charged to `meter`.
    pub(super) fn initial(&self, meter: &Meter, tag: &str, inherits: Inherits<'_>) -> Option<Value> {
        match self.initial {
            Initial::Inherited => inherits.above.written(meter),
            Initial::CurrentColor => inherits.own.written(meter),
            Initial::Hint => match &inherits.above.written(meter)? {
                Value::Text(text) => super::scene::faded_written(text).map(Value::text),
                _ => None,
            },
            Initial::Rem(_) => None,
            _ => Some(self.start(tag)),
        }
    }

    /// The value a record of this property holds on a `tag` before the
    /// machine first writes it: its initial value, for a color
    /// [`INITIAL_COLOR`], and for a length in `rem` its number of
    /// [`RECORD_REM`].
    pub(super) fn start(&self, tag: &str) -> Value {
        match self.initial {
            Initial::Number(number) => Number::new(number).map_or(Value::None, Value::Number),
            Initial::Rem(rems) => Number::new(rems * RECORD_REM).map_or(Value::None, Value::Number),
            Initial::Word(word) => Value::text(word),
            Initial::Direction => Value::text(layout(tag).1.unwrap_or("row")),
            Initial::Overflow => Value::text(if matches!(tag, words::IMAGE | words::SYMBOL | words::SVG | crate::library::CANVAS) { "clip" } else { "visible" }),
            Initial::Inherited | Initial::CurrentColor | Initial::Hint => Value::text(INITIAL_COLOR),
        }
    }

    /// Whether this property and `other` set a property of the same
    /// record: `flex` and `flex-grow` both set how much spare room the
    /// element takes.
    pub(super) fn overlaps(&self, other: &Property) -> bool {
        if words::longhands(self.name).is_some_and(|sides| sides.contains(&other.name))
            || words::longhands(other.name).is_some_and(|sides| sides.contains(&self.name))
        {
            return true;
        }
        // unmetered: two fixed rows of a fixed table
        self.aims.iter().any(|one| other.aims.iter().any(|two| one.record == two.record && one.key == two.key))
    }
}

/// Who writes a value a view shows.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Writer<'e> {
    /// Written out: the language's value, which the records hold once
    /// the one conversion ([`ValueKind::written`]) has made it each
    /// property's. A value the property cannot hold stops the compile.
    Records(Value),
    /// Worked out by the machine: a `bindings` row.
    Machine(Worked<'e>),
    /// No meaning on this element: an attribute that is not a property of
    /// the look (`label`), a text's look on an element that shows no
    /// text, which is refused where the plan is written, or a `color` that
    /// no text and no border draws in. Not drawn.
    Unmeant,
}

/// One condition guarding a static/conditional `option` inside a `select`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum SelectOptionGuard<'e> {
    /// An `if` / `else` boolean condition (`want` is `true` on `then`, `false` on `else`).
    Bool(&'e Expr, bool),
    /// A `match` or `if`/`else if` arm selector (`arm` evaluates to the 0-based case index).
    Arm(&'e Expr, usize),
}

/// What the machine works out.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Worked<'e> {
    /// A value worked out as it is: an element's content, or an attribute
    /// the look does not hold, read as the view runs or built from other
    /// values.
    Content(&'e Expr),
    /// A property of the look: `value`, or `part` while `disabled` holds,
    /// when the element's `disabled=` is read as the view runs.
    Look { value: &'e Shown, disabled: Option<(&'e Expr, &'e Shown)> },
    /// What a text whose label the machine writes is read as: `label`
    /// while it is not empty, else `words`, its content or its paragraph's
    /// runs joined ([`super::semantics::spoken`]).
    Spoken { label: &'e Expr, words: Vec<&'e Expr> },
    /// What an `input` shows while its value is empty: its `placeholder`
    /// while `value` is empty, else nothing.
    Placeholder { placeholder: &'e Expr, value: &'e Expr },
    /// The hidden state of a record of the element at `at` in its view's
    /// order, its text's or its box's: while any of what may hide it holds
    /// ([`super::semantics::Hidden`]).
    Hidden { at: usize, text: bool },
    /// Whether the host places the platform's own controls: what hides an
    /// `input`'s engine copy ([`super::scene::PLATFORM_KEY`]).
    Platform,
    /// An `input`'s focus when its `disabled=` is worked out: refused while
    /// the host places the platform's controls (when `platform` is true), or
    /// while `disabled` holds ([`super::scene::FIELD_FOCUS_KEY`]).
    FieldFocus { disabled: &'e Expr, platform: bool },
    /// A `toggle`'s default pill track background color (`#34C759` checked, `#E5E5EA` unchecked).
    ToggleTrackBg(&'e Expr),
    /// A `toggle`'s thumb alignment (`flex-end` checked, `flex-start` unchecked).
    ToggleJustify(&'e Expr),
    /// A `slider`'s normalized progress percentage in `0.0..=100.0`:
    /// `clamp((value - min) / (max - min), 0, 1) * 100`.
    SliderProgress { value: &'e Expr, min: &'e Expr, max: &'e Expr },
    /// A `progress` bar's normalized fill percentage in `0.0..=100.0`:
    /// `clamp(value / max, 0, 1) * 100`.
    ProgressFill { value: &'e Expr, max: &'e Expr },
    /// A `progress` bar's spoken percentage string, e.g. `"50%"`.
    ProgressValue { value: &'e Expr, max: &'e Expr },
    /// A `select`'s displayed trigger text: the label of the first matching
    /// static/conditional (`if`, `else if`, `match`) `option`, else `placeholder` (or `""`).
    SelectDisplay { value: &'e Expr, placeholder: Option<&'e Expr>, options: Vec<(Vec<SelectOptionGuard<'e>>, &'e Expr, &'e Expr)> },
    /// A platform `button`'s label: its `label=` if present, else its content or spoken child texts.
    ButtonLabel { label: Option<&'e Expr>, words: Vec<&'e Expr> },
    /// The face of a text that switches between faces as the view runs
    /// ([`crate::checked::FaceDecl::Running`]): its `weight` and its
    /// `slant`, each under the element's `disabled=`, as one text, such as
    /// `700 italic` ([`crate::words::FACE_KEY`]). `None` for one not
    /// given, which is 400 or upright.
    Face { weight: Option<&'e AttributeDecl>, slant: Option<&'e AttributeDecl> },
    /// A `canvas` `Input<Color>` worked out as the view runs (a light/dark
    /// theme token, a choice, or a dynamic color expression).
    CanvasColor(&'e Shown),
    /// Visibility (`true` = hidden, `false` = shown) for one candidate picture
    /// of a multi-choice publish-time media `image <expr>`.
    PictureChoice { expr: &'e Expr, path: &'e str },
    /// A `scene3d`'s reactive `environment=` expression mapped to its integer
    /// preset (`0=studio, 1=warm, 2=cool, 3=dark, 4=sunset, 5=neon`).
    Scene3dEnvironment(&'e Expr),
}

/// The value a `scene3d` script input holds when fixed at compile time: written
/// directly into its `ScriptInput*` record/command constant. `None` when the
/// machine computes and updates it at runtime.
pub(super) fn scene3d_input_fixed(
    meter: &Meter,
    tokens: &[TokenDecl],
    input: &crate::checked::Scene3dInput,
    inherits: Inherits<'_>,
) -> Option<Value> {
    meter.charge(1);
    let crate::checked::Scene3dInputValue::Value(shown) = &input.value else {
        return None;
    };
    if input.kind == crate::checked::Scene3dInputKind::Color {
        let color_prop = property("color")?;
        return written_out(meter, tokens, color_prop, crate::library::SCENE3D, shown, inherits);
    }
    match shown {
        Shown::Fixed(expr) => constant(meter, expr),
        _ => None,
    }
}

/// The value a `canvas` script input holds when fixed at compile time: written
/// directly into its `ScriptInput*` record/command constant. `None` when the
/// machine computes and updates it at runtime.
pub(super) fn canvas_input_fixed(
    meter: &Meter,
    tokens: &[TokenDecl],
    input: &crate::checked::CanvasInput,
    inherits: Inherits<'_>,
) -> Option<Value> {
    meter.charge(1);
    let crate::checked::CanvasInputValue::Value(shown) = &input.value else {
        return None;
    };
    if input.kind == crate::checked::CanvasInputKind::Color {
        let color_prop = property("color")?;
        return written_out(meter, tokens, color_prop, crate::library::CANVAS, shown, inherits);
    }
    match shown {
        Shown::Fixed(expr) => constant(meter, expr),
        _ => None,
    }
}

/// The value a declarative shader input holds when fixed at compile time.
pub(super) fn shader_input_fixed(
    meter: &Meter,
    tokens: &[TokenDecl],
    input: &crate::checked::ShaderInput,
    inherits: Inherits<'_>,
) -> Option<Value> {
    meter.charge(1);
    let crate::checked::ShaderInputValue::Value(shown) = &input.value else {
        return None;
    };
    if input.kind == crate::checked::ShaderInputKind::Color {
        let color_prop = property("color")?;
        return written_out(meter, tokens, color_prop, crate::library::SHADER, shown, inherits);
    }
    shown_fixed(meter, shown)
}

/// The compile-time constant value of a scalar `Shown`, if fixed.
/// Arbitrary Primer values (`DATA_ATTR_KIND_VALUE`) always lower as bindings so
/// compound values (shapes, lists, options) preserve their runtime representation.
pub(super) fn app_data_attr_fixed(meter: &Meter, attr: &crate::checked::AppDataAttr) -> Option<primer_plan::property::Written> {
    if attr.kind_tag == primer_plan::property::app_keys::DATA_ATTR_KIND_VALUE {
        return None;
    }
    shown_fixed(meter, &attr.value).and_then(|v| attr.kind.written(&v))
}

pub(super) fn shown_fixed(meter: &Meter, shown: &Shown) -> Option<Value> {
    meter.charge(1);
    match shown {
        Shown::Fixed(expr) => constant(meter, expr),
        _ => None,
    }
}

/// The `string` the records hold for an element's content when it is
/// written out: words, or a template of words alone. `None` when the
/// machine works it out, read as the view runs or built from other values
/// ([`Worked::Content`]). Charges `meter` for what it reads ([`constant`]).
pub(super) fn content(meter: &Meter, content: &Content) -> Option<Value> {
    meter.charge(1);
    match content {
        Content::Fixed(expr) => constant(meter, expr),
        Content::Bound(_) => None,
    }
}

/// Who writes `attribute` of `element`, which `inherits` its color. A
/// look with a value written out is the records'; one read as the view
/// runs, built from other values, chosen by a style as the view runs, or
/// chosen by `disabled=` as the view runs, the machine's. A `disabled=`
/// written out chooses once.
pub(super) fn attribute<'e>(meter: &Meter, tokens: &[TokenDecl], element: &'e ElementDecl, attribute: &'e AttributeDecl, inherits: Inherits<'_>) -> Writer<'e> {
    meter.charge(1);
    let Some(property) = property(&attribute.name.text) else {
        // The attributes the look does not hold that the checker lets
        // through are what a screen reader is told: `label=`, `role=` and
        // `checked=`, written to a semantic record ([`super::semantics`]).
        return super::semantics::attribute(element, attribute);
    };
    if !means(element, property) || (property.initial == Initial::Inherited && !inherits.followed) {
        return Writer::Unmeant;
    }
    decided(meter, tokens, element, attribute, property, inherits)
}

/// Who writes `attribute` of a component used in a view, where it is
/// placed ([`crate::words::USE_PLACEMENT`]), which lands in its host's
/// item record: decided as an element's look is ([`decided`]), with no
/// `disabled=` and no color to inherit.
pub(super) fn placement<'e>(meter: &Meter, tokens: &[TokenDecl], attribute: &'e AttributeDecl) -> Writer<'e> {
    meter.charge(1);
    let Some(property) = property(&attribute.name.text) else {
        return Writer::Unmeant;
    };
    deciding(meter, tokens, "", None, attribute, property, PLACED)
}

/// What where a use or a view's root is placed inherits: no color, and
/// no scheme fixed above it.
pub(super) const PLACED: Inherits<'static> = Inherits { above: Ink::Initial, own: Ink::Initial, followed: false, scheme: None, inherited_scheme: false };

/// Who writes `attribute` of `element`, the root element of a component's
/// view, where the root is placed: [`attribute`], for a property of the
/// look that is no color.
pub(super) fn root_placement<'e>(meter: &Meter, tokens: &[TokenDecl], element: &'e ElementDecl, attribute: &'e AttributeDecl) -> Writer<'e> {
    self::attribute(meter, tokens, element, attribute, PLACED)
}

/// Who writes `attribute`, a property of the look, of `element`, whatever
/// draws it: [`attribute`], once it has a meaning there.
fn decided<'e>(meter: &Meter, tokens: &[TokenDecl], element: &'e ElementDecl, attribute: &'e AttributeDecl, property: &Property, inherits: Inherits<'_>) -> Writer<'e> {
    deciding(meter, tokens, &element.tag.text, element.disabled.as_ref(), attribute, property, inherits)
}

/// [`decided`] for what has the tag `tag`, laid out as [`layout`] says,
/// and `disabled=` when it is a control that takes one.
fn deciding<'e>(
    meter: &Meter,
    tokens: &[TokenDecl],
    tag: &str,
    disabled: Option<&'e Shown>,
    attribute: &'e AttributeDecl,
    property: &Property,
    inherits: Inherits<'_>,
) -> Writer<'e> {
    let (value, disabled) = attribute.held(disabled);
    if disabled.is_none()
        && let Some(written) = written_out(meter, tokens, property, tag, value, inherits)
    {
        return Writer::Records(written);
    }
    Writer::Machine(Worked::Look { value, disabled })
}

/// The value `shown` is for `property` on a `tag` that `inherits` its
/// color, when it is written out, as the language's own value: a number,
/// or the text the look is written in. `None` for a value read as the view
/// runs, built from other values, or chosen as the view runs, and for a
/// property left out whose initial value is a color the machine works out.
pub(super) fn written_out(meter: &Meter, tokens: &[TokenDecl], property: &Property, tag: &str, shown: &Shown, inherits: Inherits<'_>) -> Option<Value> {
    match shown {
        Shown::Fixed(expr) => constant(meter, expr),
        Shown::Bound(_) | Shown::Chosen { .. } => None,
        Shown::Percent(percent) => Some(Value::text(format!("{}{}", Number::new(*percent)?.text(), primer_plan::property::words::PERCENT))),
        Shown::Keyword(written) => {
            meter.charge(written.len());
            Some(Value::text(written.clone()))
        }
        // A value the environment decides is the machine's where it reads
        // the environment as the view runs, and else its one constant.
        Shown::Color(_) | Shown::Gradient(_) | Shown::Shadow(_) | Shown::InsetShadow(_) | Shown::Filter(_) | Shown::BackdropFilter(_) | Shown::Token(_) | Shown::Length(_) => {
            fixed(meter, shown.environed(tokens)?, inherits.scheme)
        }
        // Never held past the checker, which places each side of a
        // `padding` or `margin` on its own longhand.
        Shown::Sides(_) | Shown::Apart(_) => None,
        // Records of its own, no value of a property ([`super::scene`]).
        Shown::Transition(_) => None,
        Shown::Unset => property.initial(meter, tag, inherits),
    }
}

/// The one value `environed` is under `scheme`, when that is one whatever
/// the environment's ([`Environed::fixed`]), charged to `meter`.
fn fixed(meter: &Meter, environed: Environed<'_>, scheme: Option<Scheme>) -> Option<Value> {
    let value = environed.fixed(scheme)?;
    meter.charge(value.len());
    Some(Value::text(value.to_string()))
}

/// Where a machine-worked `color` comes from inside a component: either an
/// element at that index in its view's order, or the component's own inherited
/// `color` prop passed down from its use site.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum ColorSource {
    Element(usize),
    Inherited,
}

/// Where the color an element's texts and borders draw in comes from: a
/// name for it, which holds no copy of a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    /// No `color` on it or above it: [`INITIAL_COLOR`].
    Initial,
    /// The `color` of the element at this place in its view's order,
    /// written out: its row holds the value, once.
    Written(usize),
    /// A `color` the machine works out, either on an element in this view or
    /// inherited into the component from its use site.
    Worked(ColorSource),
}

/// The color an element's texts and borders draw in, as its [`Source`]
/// names it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Ink<'i> {
    /// No `color` on it or above it: [`INITIAL_COLOR`].
    Initial,
    /// A `color` written out: its value, held once by the element that
    /// gives it, which the records write.
    Written(&'i Value),
    /// A `color` the machine works out: each text and border that follows it
    /// is one more target of its address.
    Worked(ColorSource),
}

impl Ink<'_> {
    /// Its value when it is written out, a copy charged to `meter`: `None`
    /// when the machine works it out.
    pub(super) fn written(&self, meter: &Meter) -> Option<Value> {
        let value = match self {
            Ink::Initial => Value::text(INITIAL_COLOR),
            Ink::Written(value) => (*value).clone(),
            Ink::Worked(_) => return None,
        };
        meter.charge(match &value {
            Value::Text(text) => text.len(),
            _ => 1,
        });
        Some(value)
    }
}

/// The color an element inherits, and its own.
#[derive(Debug, Clone, Copy)]
pub(super) struct Inherits<'i> {
    /// The color of the element above it: a `color` left out is it, and a
    /// text with no `color` of its own draws in it.
    pub(super) above: Ink<'i>,
    /// Its own color: a `border-color` left out is it, and a border with
    /// no `border-color` draws in it.
    pub(super) own: Ink<'i>,
    /// Whether a text or a border draws in its own `color`, so the
    /// `color` it gives has a meaning there.
    pub(super) followed: bool,
    /// The scheme `color-scheme` fixes on it or on an element above it:
    /// `None` where it follows the environment's (or the component's
    /// inherited `color-scheme` prop when `inherited_scheme` is true).
    pub(super) scheme: Option<Scheme>,
    /// True when `scheme` is `None` and the component receives a synthetic
    /// inherited `color-scheme` prop from its use sites.
    pub(super) inherited_scheme: bool,
}

/// How an element has a property of the look ([`has`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Has {
    /// It gives the property ([`gives`]).
    pub(super) given: bool,
    /// Its animation keys the property in a frame.
    pub(super) keyed: bool,
}

impl Has {
    /// Whether it gives the property or its animation keys it: either way
    /// its records hold the property.
    pub(super) fn any(self) -> bool {
        self.given || self.keyed
    }
}

/// Whether `element` gives the property `name` and whether an animation
/// keys it, its own or one it joins as a heading of that animation's
/// block names it: the one answer the scene writes the records by, the
/// colors are worked out by ([`inks`]) and an animation is checked and
/// keyed by ([`super::scene::motion`]). Every question of whether an
/// element has a property of the look is asked here.
pub(super) fn has(meter: &Meter, element: &ElementDecl, keyframes: &[KeyframesDecl], name: &str) -> Has {
    let keyed = meter.each(element.keying()).any(|animation| {
        keyframes.get(animation.keyframes).is_some_and(|block| meter.each(animation.keyed(block)).any(|frame| meter.each(&frame.keys).any(|key| key.property == name)))
    });
    Has { given: gives(meter, element, name), keyed }
}

/// Whether `element` gives the property `name` where it means something
/// ([`means`]): an attribute of its own (on itself, from its style, on
/// either side of a `class=` choice, or in a `:disabled` part) that sets
/// it ([`sets`]).
pub(super) fn gives(meter: &Meter, element: &ElementDecl, name: &str) -> bool {
    property(name).is_some_and(|property| means(element, property)) && meter.each(&element.attributes).any(|attribute| sets(meter, &attribute.name.text, name))
}

/// Whether the attribute `attribute` sets the property `name`: its own,
/// or one whose records hold every one of `name`'s, as `flex` sets
/// `flex-grow`.
pub(super) fn sets(meter: &Meter, attribute: &str, name: &str) -> bool {
    if attribute == name || words::longhands(attribute).is_some_and(|sides| sides.contains(&name)) {
        return true;
    }
    let (Some(attribute), Some(property)) = (property(attribute), property(name)) else { return false };
    // A property whose records are its own, a gradient's, is set by
    // itself alone.
    if property.aims.is_empty() {
        return false;
    }
    meter.charge(attribute.aims.len().saturating_mul(property.aims.len()));
    // unmetered: two fixed rows of a fixed table, charged above
    property.aims.iter().all(|one| attribute.aims.iter().any(|two| one.record == two.record && one.key == two.key))
}

/// Whether `property` means something on `element`: a text's look only on
/// one that shows text, or a paragraph of runs (its `text-align`,
/// `text-overflow`, `white-space`), and `text-decoration` and
/// `text-transform` only on a `text` (plain or paragraph; an `input`
/// draws its text natively unchanged).
pub(super) fn means(element: &ElementDecl, property: &Property) -> bool {
    if matches!(property.name, words::TEXT_DECORATION | words::TEXT_TRANSFORM) {
        return element.content.is_some() || element.paragraph();
    }
    !property.text || element.shows_text() || element.paragraph()
}

/// How an element's border is drawn in the scene's records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BorderPlan {
    /// No border: nothing gives or keys a border, or every side's style is
    /// statically `"none"`.
    None,
    /// One `Stroke`, `SolidColor` and `BoxBorder` covering all four sides
    /// (default `sides = 15`), used when color and style are uniform across
    /// the box.
    Uniform,
    /// One `Stroke`, `SolidColor` and `BoxBorder` (with `sides = 1 << i`)
    /// for each active side (`[top, right, bottom, left]`), used when any
    /// side has its own color or style.
    Sides([bool; 4]),
}

/// Whether `element` gives `name` as a static `"none"` border style.
fn static_none(meter: &Meter, element: &ElementDecl, name: &str) -> bool {
    let Some(attribute) = meter.each(&element.attributes).find(|attribute| attribute.name.text == name) else { return false };
    let (value, disabled) = attribute.held(element.disabled.as_ref());
    disabled.is_none()
        && match value {
            Shown::Keyword(word) => word == words::NONE,
            Shown::Fixed(Expr { kind: ExprKind::Text(word), .. }) => word == words::NONE,
            _ => false,
        }
}

/// How `element`'s border is drawn: none, one uniform `BoxBorder`, or one
/// `BoxBorder` per active side when sides differ in color or style.
pub(super) fn border_plan(meter: &Meter, element: &ElementDecl, keyframes: &[KeyframesDecl]) -> BorderPlan {
    let direct_given = |name: &str| meter.each(&element.attributes).any(|attribute| attribute.name.text == name);
    let per_side = words::BORDER_COLOR_SIDES.iter().any(|name| direct_given(name) || has(meter, element, keyframes, name).keyed) // unmetered: four sides
        || words::BORDER_STYLE_SIDES.iter().any(|name| direct_given(name)); // unmetered: four sides
    let all_none = static_none(meter, element, "border-style");
    if !per_side {
        if all_none {
            return BorderPlan::None;
        }
        let any = has(meter, element, keyframes, "border-width").any()
            || words::BORDER_WIDTH_SIDES.iter().any(|name| direct_given(name) || has(meter, element, keyframes, name).keyed) // unmetered: four sides
            || has(meter, element, keyframes, "border-color").any()
            || direct_given("border-style");
        return if any { BorderPlan::Uniform } else { BorderPlan::None };
    }
    let all_width = has(meter, element, keyframes, "border-width").any();
    let all_color = has(meter, element, keyframes, "border-color").any();
    let all_style = direct_given("border-style");
    let mut active = [false; 4];
    for (i, slot) in active.iter_mut().enumerate() { // unmetered: four sides
        let (Some(&w), Some(&c), Some(&s)) = (words::BORDER_WIDTH_SIDES.get(i), words::BORDER_COLOR_SIDES.get(i), words::BORDER_STYLE_SIDES.get(i)) else {
            continue;
        };
        if all_none || static_none(meter, element, s) {
            continue;
        }
        *slot = all_width
            || direct_given(w)
            || has(meter, element, keyframes, w).keyed
            || all_color
            || direct_given(c)
            || has(meter, element, keyframes, c).keyed
            || all_style
            || direct_given(s);
    }
    if active.iter().any(|&on| on) { BorderPlan::Sides(active) } else { BorderPlan::None } // unmetered: four sides
}

/// Whether `element`'s four corners can differ (it carries a per-corner
/// radius attribute that did not collapse to uniform `border-radius`, or an
/// animation keys any corner longhand on it), so `LayoutComponentStyleBase`
/// must set `linkCornerRadius = false` for the engine to read each corner
/// independently.
pub(super) fn unlinked_corners(meter: &Meter, element: &ElementDecl, keyframes: &[KeyframesDecl]) -> bool {
    let direct_given = |name: &str| meter.each(&element.attributes).any(|attribute| attribute.name.text == name);
    words::BORDER_RADIUS_CORNERS.iter().any(|name| direct_given(name) || has(meter, element, keyframes, name).keyed) // unmetered: four corners
}

/// Whether any side of `element`'s border draws in its own color: it has
/// at least one active border side with no color given, which its records
/// then hold as CSS's `currentcolor` wherever an animation does not key it.
pub(super) fn border_follows(meter: &Meter, element: &ElementDecl, keyframes: &[KeyframesDecl]) -> bool {
    match border_plan(meter, element, keyframes) {
        BorderPlan::None => false,
        BorderPlan::Uniform => !gives(meter, element, "border-color"),
        BorderPlan::Sides(active) => {
            !gives(meter, element, "border-color")
                && active.into_iter().zip(words::BORDER_COLOR_SIDES).any(|(on, name)| on && !gives(meter, element, name)) // unmetered: four sides
        }
    }
}

/// The value `element` starts with of the property `name` that it does
/// not give, where its tag gives it one: a `spacer`'s grow in `above`
/// ([`SPACER_GROW`], [`super::view::starts_growing`]) and a `symbol`'s
/// shrink of 0. The scene writes it, and an animation's checks read it.
pub(super) fn starting(meter: &Meter, element: &ElementDecl, above: Option<&ElementDecl>, name: &str) -> Option<f64> {
    match name {
        "flex-grow" if element.tag.text == words::SPACER && super::view::starts_growing(meter, &element.attributes, &[], above) => Some(SPACER_GROW),
        "flex-shrink" if element.symbol.is_some() && !gives(meter, element, name) => Some(0.0),
        _ => None,
    }
}

/// Whether the property `name` of a used component's top element is its
/// use's: where it sits among the elements around the use
/// ([`crate::words::USE_PLACEMENT`]). The scene writes it in the use's
/// host, and an animation of that element cannot key it.
pub(super) fn placed_by_use(name: &str) -> bool {
    words::USE_PLACEMENT.contains(&name) // unmetered: a fixed list of words
}

/// Whether `element`'s resting value of a property, its own, which it
/// shows wherever no animation keys it, is written out or worked out as
/// the view runs.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Resting {
    /// Written out: the value, as the property reads it.
    Written(Value),
    /// Worked out as the view runs.
    Worked,
}

/// Who writes `element`'s resting value of `property`, which `inherits`
/// its color, in `above`, by the decisions the scene writes the records
/// by: the attribute that sets it last ([`sets`], [`attribute`]), as the
/// property reads a shorthand's value; else the value its tag starts it
/// with ([`starting`]); else its initial value ([`Property::initial`]).
/// An animation's checks read it where the plan is written, before any
/// record is; the value a frame holds is read back from the records
/// ([`super::scene::motion`]).
pub(super) fn resting(meter: &Meter, tokens: &[TokenDecl], element: &ElementDecl, above: Option<&ElementDecl>, property: &'static Property, inherits: Inherits<'_>) -> Resting {
    // If any overlapping attribute is worked out as the view runs (for
    // example `border-top-width` worked out while a frame keys `border-width`),
    // this property's resting value is worked out too.
    let any_worked = meter.each(&element.attributes).any(|attribute| {
        self::property(&attribute.name.text).is_some_and(|other| other.overlaps(property))
            && matches!(self::attribute(meter, tokens, element, attribute, inherits), Writer::Machine(_))
    });
    if any_worked {
        return Resting::Worked;
    }
    let given = meter.each(&element.attributes).filter(|attribute| sets(meter, &attribute.name.text, property.name)).last();
    if let Some(given) = given {
        match attribute(meter, tokens, element, given, inherits) {
            Writer::Records(value)
                if given.name.text == property.name
                    || words::longhands(&given.name.text).is_some_and(|sides| sides.contains(&property.name)) =>
            {
                return Resting::Written(value);
            }
            // A shorthand's value, as the record of the property's first
            // aim reads it: `flex=2` is a grow of 2.
            Writer::Records(value) => {
                let first = property.aims.first();
                let read = self::property(&given.name.text).and_then(|shorthand| {
                    // unmetered: a fixed row of a fixed table
                    let aim = shorthand.aims.iter().find(|aim| first.is_some_and(|first| first.record == aim.record && first.key == aim.key))?;
                    match aim.kind.written(&value)? {
                        primer_plan::property::Written::Number(number) => Value::number(f64::from(number)),
                        _ => None,
                    }
                });
                return read.map_or(Resting::Worked, Resting::Written);
            }
            Writer::Machine(_) => return Resting::Worked,
            Writer::Unmeant => {}
        }
    }
    if let Some(start) = starting(meter, element, above, property.name).and_then(Value::number) {
        return Resting::Written(start);
    }
    property.initial(meter, element.tag.text.as_str(), inherits).map_or(Resting::Worked, Resting::Written)
}

/// Each element of a view, in the view's order, and the color it inherits
/// and its own, plus whether the view holds any file-held or made text
/// with no `font-size`: the one answer the plan's rows and the records
/// both read.
pub(super) struct Inks<'e> {
    rows: Vec<Inked<'e>>,
    unsized_file: bool,
    unsized_made: bool,
    inherited_color_file: bool,
    inherited_color_made: bool,
    inherited_scheme: bool,
}

/// One element: where its color and the color above it come from, each a
/// name, and the value of its own `color` when that is written out.
struct Inked<'e> {
    element: &'e ElementDecl,
    above: Source,
    own: Source,
    written: Option<Value>,
    followed: bool,
    scheme: Option<Scheme>,
}

/// The ink `source` names among `rows`: `None` for a place no row holds a
/// written color at.
fn ink<'r>(rows: &'r [Inked<'_>], source: Source) -> Option<Ink<'r>> {
    Some(match source {
        Source::Initial => Ink::Initial,
        Source::Written(at) => Ink::Written(rows.get(at)?.written.as_ref()?),
        Source::Worked(at) => Ink::Worked(at),
    })
}

impl<'e> Inks<'e> {
    /// What the element at `at`, in its view's order, inherits.
    pub(super) fn of(&self, at: usize) -> Option<Inherits<'_>> {
        let row = self.rows.get(at)?;
        Some(Inherits {
            above: ink(&self.rows, row.above)?,
            own: ink(&self.rows, row.own)?,
            followed: row.followed,
            scheme: row.scheme,
            inherited_scheme: row.scheme.is_none() && self.inherited_scheme,
        })
    }

    /// Whether the view has any file-held element that shows text and gives
    /// no `font-size`, on itself or from its style.
    pub(super) fn has_unsized_file(&self) -> bool {
        self.unsized_file
    }

    /// Whether the view has any command-made element that shows text and
    /// gives no `font-size`, on itself or from its style.
    pub(super) fn has_unsized_made(&self) -> bool {
        self.unsized_made
    }

    /// Whether the view has any file-held element that follows the
    /// component's inherited `color` prop.
    pub(super) fn has_inherited_color_file(&self) -> bool {
        self.inherited_color_file
    }

    /// Whether the view has any command-made element that follows the
    /// component's inherited `color` prop.
    pub(super) fn has_inherited_color_made(&self) -> bool {
        self.inherited_color_made
    }

    /// The element at `at`, and its `color`.
    pub(super) fn colored(&self, at: usize) -> Option<(&'e ElementDecl, &'e AttributeDecl)> {
        let element = self.rows.get(at)?.element;
        Some((element, element.attributes.iter().find(|attribute| attribute.name.text == "color")?)) // unmetered: an element's attributes, read once for each color worked out
    }
}

/// Each element still to read for [`inks`], the place of the element it
/// is in and of the nearest above it with a `color`, and whether it sits
/// on a command-made route.
type Pending<'e> = Vec<(&'e ElementDecl, Option<usize>, Option<usize>, bool)>;

/// Each element of `nodes` pushed to be read, in reverse, so the first is
/// read first.
fn push<'e>(
    meter: &Meter,
    pending: &mut Pending<'e>,
    nodes: &'e [ViewNode],
    parent: Option<usize>,
    source: Option<usize>,
    in_made: bool,
    arm_made: &dyn Fn(&ViewNode) -> bool,
) {
    for node in meter.each(nodes.iter().rev()) {
        push_node(pending, node, parent, source, in_made, arm_made);
    }
}

/// One node of [`push`]: an element, each side of an `if` in reverse, and
/// nothing for a component used in the view, a `for`'s row's too, which is
/// no element of it: its colors are its own view's, and nothing passes
/// into it.
fn push_node<'e>(pending: &mut Pending<'e>, node: &'e ViewNode, parent: Option<usize>, source: Option<usize>, in_made: bool, arm_made: &dyn Fn(&ViewNode) -> bool) {
    match node {
        ViewNode::Element(element) => pending.push((element, parent, source, in_made)),
        ViewNode::Use(_) | ViewNode::For(_) | ViewNode::Children { .. } => {}
        ViewNode::If { then, otherwise, .. } => {
            if let Some(otherwise) = otherwise {
                push_node(pending, otherwise, parent, source, in_made || arm_made(otherwise), arm_made);
            }
            push_node(pending, then, parent, source, in_made || arm_made(then), arm_made);
        }
        ViewNode::Match { cases, .. } => {
            for case in cases.iter().rev() { // unmetered: one for each case, each pushed once
                push_node(pending, &case.shows, parent, source, in_made || arm_made(&case.shows), arm_made);
            }
        }
    }
}

/// Where each element of `view` takes its color from, in the view's order:
/// the element above's color, or its own `color`, written out or worked
/// out; and whether the view holds any file-held or command-made text with
/// no `font-size`: `made` says whether an element takes the instance-made
/// route, and `arm_made` says whether a side of an `if` or case of a
/// `match` takes the created route. Each element is read once, after every
/// element above it.
pub(super) fn inks<'e>(
    meter: &Meter,
    tokens: &[TokenDecl],
    keyframes: &[KeyframesDecl],
    view: &'e [ViewNode],
    inherited_color: bool,
    inherited_scheme: bool,
    made: &dyn Fn(&ElementDecl) -> bool,
    arm_made: &dyn Fn(&ViewNode) -> bool,
) -> Inks<'e> {
    let mut rows: Vec<Inked<'e>> = Vec::new();
    let mut unsized_file = false;
    let mut unsized_made = false;
    let mut inherited_color_file = false;
    let mut inherited_color_made = false;
    let root_color = if inherited_color { Source::Worked(ColorSource::Inherited) } else { Source::Initial };
    // Each element still to read, the place of the element it is in and
    // of the nearest above it with a `color`, and whether it is made.
    let mut pending: Pending<'e> = Vec::new();
    push(meter, &mut pending, view, None, None, false, arm_made);
    while let Some((element, parent, source, above_made)) = pending.pop() {
        meter.charge(element.attributes.len().saturating_add(1));
        let is_made = above_made || made(element);
        let at = rows.len();
        // Each element names where its color comes from; only the element
        // that gives a color written out holds its value.
        let above = parent.and_then(|parent| rows.get(parent)).map_or(root_color, |row| row.own);
        // Its own `color-scheme`, else the one above it.
        let scheme = element.scheme.or_else(|| parent.and_then(|parent| rows.get(parent)).and_then(|row| row.scheme));
        let color = element.attributes.iter().find(|attribute| attribute.name.text == "color"); // unmetered: charged above
        let (own, written) = match (color, property("color"), ink(&rows, above)) {
            (Some(attribute), Some(property), Some(inherited)) => {
                // A `color` left out is the color above: its own is not read.
                let inherits = Inherits {
                    above: inherited,
                    own: inherited,
                    followed: true,
                    scheme,
                    inherited_scheme: scheme.is_none() && inherited_scheme,
                };
                match decided(meter, tokens, element, attribute, property, inherits) {
                    Writer::Records(value) => (Source::Written(at), Some(value)),
                    _ => (Source::Worked(ColorSource::Element(at)), None),
                }
            }
            _ => (above, None),
        };
        let own_source = if color.is_some() { Some(at) } else { source };
        if element.shows_text() && !gives(meter, element, TEXT_SIZE) {
            if is_made {
                unsized_made = true;
            } else {
                unsized_file = true;
            }
        }
        let draws_color = element.draws_in_color();
        let border_color = border_follows(meter, element, keyframes);
        if (draws_color || border_color) && own == Source::Worked(ColorSource::Inherited) {
            if is_made {
                inherited_color_made = true;
            } else {
                inherited_color_file = true;
            }
        }
        rows.push(Inked { element, above, own, written, followed: false, scheme });
        // Each text, `symbol` and border that draws in a color gives that
        // `color` a meaning.
        let text = draws_color.then_some(own_source).flatten();
        let border = border_color.then_some(own_source).flatten();
        for followed in [text, border].into_iter().flatten() { // unmetered: two at most
            if let Some(row) = rows.get_mut(followed) {
                row.followed = true;
            }
        }
        push(meter, &mut pending, &element.children, Some(at), own_source, is_made, arm_made);
    }
    Inks { rows, unsized_file, unsized_made, inherited_color_file, inherited_color_made, inherited_scheme }
}

/// Whether every value `shown` may be is a number, so the machine works it
/// out as one; otherwise as text, in the form the look is written in.
pub(super) fn numeric(meter: &Meter, property: &Property, shown: &Shown) -> bool {
    meter.charge(1);
    match shown {
        Shown::Bound(expr) | Shown::Fixed(expr) => expr.ty == Ty::Number,
        Shown::Unset => matches!(property.initial, Initial::Number(_) | Initial::Rem(_)),
        Shown::Chosen { then, otherwise, .. } => numeric(meter, property, then) && numeric(meter, property, otherwise),
        // A length the machine works out from the insets is a number.
        Shown::Length(_) => true,
        Shown::Percent(_)
        | Shown::Color(_)
        | Shown::Gradient(_)
        | Shown::Shadow(_)
        | Shown::InsetShadow(_)
        | Shown::Filter(_)
        | Shown::BackdropFilter(_)
        | Shown::Keyword(_)
        | Shown::Token(_)
        | Shown::Sides(_)
        | Shown::Apart(_)
        | Shown::Transition(_) => false,
    }
}

/// The value `expr` is when it is written out (a number, a negative
/// number, a true or false, a text, or a template of text alone), as the
/// language's own value: what the machine would work it out to. `None`
/// for anything read as the view runs or built from other values, which
/// the machine works out. A text is copied, so `meter` is charged its
/// length, and a template each part.
pub(super) fn constant(meter: &Meter, expr: &Expr) -> Option<Value> {
    match &expr.kind {
        ExprKind::Number(number) => Value::number(*number),
        ExprKind::Negative(inner) => match &inner.kind {
            ExprKind::Number(number) => Value::number(-number),
            _ => None,
        },
        ExprKind::Boolean(value) => Some(Value::Bool(*value)),
        ExprKind::Text(text) => {
            meter.charge(text.len());
            Some(Value::text(text.clone()))
        }
        ExprKind::Template(parts) => {
            let mut text = String::new();
            for part in meter.each(parts) {
                match part {
                    Part::Text(part) => {
                        meter.charge(part.len());
                        text.push_str(part);
                    }
                    Part::Value(_) => return None,
                }
            }
            Some(Value::text(text))
        }
        _ => None,
    }
}

/// The engine's type and property keys the records name, each found by
/// its name in the engine's registry.
#[derive(Clone, Copy)]
pub(crate) struct Keys {
    keys: &'static BTreeMap<&'static str, u16>,
}

/// Every name [`Keys`] answers beside the keys of [`PROPERTIES`]: the
/// types first, then the properties.
const NAMES: &[&str] = &[
    "BackboardBase",
    "ArtboardBase",
    "LayoutComponentBase",
    "LayoutCssStyleBase",
    "LayoutComponentStyleBase",
    "FillBase",
    "StrokeBase",
    "TrimPathBase",
    "DashPathBase",
    "DashBase",
    "BoxBorderBase",
    "SolidColorBase",
    "TextBase",
    "TextValueRunBase",
    "TextStylePaintBase",
    "TextStyleDecorationBase",
    "TextStyleCssTextBase",
    "TextStyleAxisBase",
    "FontAssetBase",
    "ImageAssetBase",
    "ImageBase",
    "VideoAssetBase",
    "VideoBase",
    "ScriptAssetBase",
    "ShaderAssetBase",
    "ScriptedDrawableBase",
    "ScriptInputNumberBase",
    "ScriptInputBooleanBase",
    "ScriptInputStringBase",
    "ScriptInputColorBase",
    "ScriptInputTriggerBase",
    "ScriptInputImageBase",
    "ScriptInputVideoBase",
    "ScriptInputArtboardBase",
    "ShaderDrawableBase",
    "ShaderEffectBase",
    "ShaderPaintBase",
    "ShaderInputFloatBase",
    "ShaderInputVec2Base",
    "ShaderInputVec3Base",
    "ShaderInputVec4Base",
    "ShaderInputColorBase",
    "ShaderInputBoolBase",
    "ShaderInputIntBase",
    "ShaderInputImageBase",
    "ShaderInputVideoBase",
    "ShaderPassBase",
    "Model3dAssetBase",
    "Model3dBase",
    "Scene3dBase",
    "Scene3dEventSlotBase",
    "ScriptInputModel3dBase",
    "ScriptInputMaterial3dBase",
    "LayoutParticipantBase",
    "EventBase",
    "StateMachineBase",
    "StateMachineNumberBase",
    "StateMachineLayerBase",
    "StateMachineListenerBase",
    "ListenerInputTypeBase",
    "ListenerInputTypeSemanticBase",
    "SemanticInputBase",
    "ListenerFireEventBase",
    "EntryStateBase",
    "AnyStateBase",
    "ExitStateBase",
    "LinearAnimationBase",
    "AnimationStateBase",
    "SemanticDataBase",
    "NestedArtboardLayoutBase",
    "NestedStateMachineBase",
    "NestedNumberBase",
    "ArtboardComponentListBase",
    "KeyedRowArtboardBase",
    "NodeBase",
    "ScrollConstraintBase",
    "ElasticScrollPhysicsBase",
    "TextInputBase",
    "TextInputTextBase",
    "TextInputSelectionBase",
    "TextInputCursorBase",
    "FocusDataBase",
    "ListenerInputTypeKeyboardBase",
    "KeyboardInputBase",
    "NodeBase",
    "ShapeBase",
    "PointsPathBase",
    "StraightVertexBase",
    "CubicDetachedVertexBase",
    "ClippingShapeBase",
    "LiveFlightBase",
    "LiveStepBase",
    "LiveStepUnitBase",
    "ComponentOriginBase",
    "LinearGradientBase",
    "RadialGradientBase",
    "GradientStopBase",
    "BoxGradientBase",
    "FeatherBase",
    "FeatherBase::spaceValuePropertyKey",
    "BoxShadowBase",
    "BoxFilterBase",
    "ComponentOriginBase::originXPropertyKey",
    "ComponentOriginBase::originYPropertyKey",
    "ComponentBase::namePropertyKey",
    "ComponentBase::parentIdPropertyKey",
    "LayoutComponentBase::widthPropertyKey",
    "LayoutComponentBase::heightPropertyKey",
    "LayoutComponentBase::styleIdPropertyKey",
    "LayoutComponentStyleBase::linkCornerRadiusPropertyKey",
    "LayoutCssStyleBase::positionPropertyKey",
    "LayoutCssStyleBase::zIndexKindPropertyKey",
    "LayoutCssStyleBase::zIndexPropertyKey",
    "DrawableBase::drawableFlagsPropertyKey",
    "WorldTransformComponentBase::opacityPropertyKey",
    "TrimPathBase::startPropertyKey",
    "TrimPathBase::endPropertyKey",
    "TrimPathBase::offsetPropertyKey",
    "TrimPathBase::modeValuePropertyKey",
    "DashPathBase::offsetPropertyKey",
    "DashBase::lengthPropertyKey",
    "SolidColorBase::colorValuePropertyKey",
    "BoxBorderBase::sidesPropertyKey",
    "BoxBorderBase::stylePropertyKey",
    "GradientStopBase::colorValuePropertyKey",
    "GradientStopBase::positionPropertyKey",
    "BoxGradientBase::anglePropertyKey",
    "BoxGradientBase::toCornerPropertyKey",
    "BoxGradientBase::shapePropertyKey",
    "BoxGradientBase::sizePropertyKey",
    "BoxGradientBase::centerXPropertyKey",
    "BoxGradientBase::centerXPercentPropertyKey",
    "BoxGradientBase::centerYPropertyKey",
    "BoxGradientBase::centerYPercentPropertyKey",
    "BoxGradientBase::radiusXPropertyKey",
    "BoxGradientBase::radiusXPercentPropertyKey",
    "BoxGradientBase::radiusYPropertyKey",
    "BoxGradientBase::radiusYPercentPropertyKey",
    "TextValueRunBase::textPropertyKey",
    "TextValueRunBase::styleIdPropertyKey",
    "TextValueRunBase::pressablePropertyKey",
    "TextStyleBase::fontSizePropertyKey",
    "TextStyleBase::fontAssetIdPropertyKey",
    "TextStyleAxisBase::tagPropertyKey",
    "TextStyleAxisBase::axisValuePropertyKey",
    "AssetBase::namePropertyKey",
    "FileAssetBase::assetIdPropertyKey",
    "DrawableAssetBase::widthPropertyKey",
    "DrawableAssetBase::heightPropertyKey",
    "ImageBase::assetIdPropertyKey",
    "ImageBase::fitPropertyKey",
    "VideoAssetBase::sourceKeyPropertyKey",
    "VideoAssetBase::contentTypePropertyKey",
    "VideoBase::autoplayPropertyKey",
    "VideoBase::loopPropertyKey",
    "VideoBase::mutedPropertyKey",
    "VideoBase::volumePropertyKey",
    "VideoBase::playbackRatePropertyKey",
    "VideoBase::posterAssetIdPropertyKey",
    "VideoBase::audioPolicyPropertyKey",
    "VideoBase::pausedPropertyKey",
    "VideoBase::positionPropertyKey",
    "ScriptedDrawableBase::scriptAssetIdPropertyKey",
    "CustomPropertyNumberBase::propertyValuePropertyKey",
    "CustomPropertyBooleanBase::propertyValuePropertyKey",
    "CustomPropertyStringBase::propertyValuePropertyKey",
    "CustomPropertyColorBase::propertyValuePropertyKey",
    "CustomPropertyTriggerBase::propertyValuePropertyKey",
    "ScriptInputImageBase::assetIdPropertyKey",
    "ScriptInputVideoBase::assetIdPropertyKey",
    "ScriptInputArtboardBase::artboardIdPropertyKey",
    "ShaderDrawableBase::shaderAssetIdPropertyKey",
    "ShaderDrawableBase::geometryKindPropertyKey",
    "ShaderDrawableBase::gridColumnsPropertyKey",
    "ShaderDrawableBase::gridRowsPropertyKey",
    "ShaderDrawableBase::instanceCountPropertyKey",
    "ShaderDrawableBase::vertexCountPropertyKey",
    "ShaderDrawableBase::pausedPropertyKey",
    "ShaderDrawableBase::timeScalePropertyKey",
    "ShaderDrawableBase::hasFeedbackPropertyKey",
    "ShaderDrawableBase::resolutionScalePropertyKey",
    "ShaderDrawableBase::depthPropertyKey",
    "ShaderEffectBase::shaderAssetIdPropertyKey",
    "ShaderEffectBase::enabledPropertyKey",
    "ShaderEffectBase::maxSampleOffsetPropertyKey",
    "ShaderEffectBase::geometryKindPropertyKey",
    "ShaderEffectBase::gridColumnsPropertyKey",
    "ShaderEffectBase::gridRowsPropertyKey",
    "ShaderEffectBase::pausedPropertyKey",
    "ShaderEffectBase::timeScalePropertyKey",
    "ShaderEffectBase::resolutionScalePropertyKey",
    "ShaderPaintBase::shaderAssetIdPropertyKey",
    "ShaderPaintBase::opacityPropertyKey",
    "ShaderPaintBase::pausedPropertyKey",
    "ShaderPaintBase::timeScalePropertyKey",
    "ShaderInputFloatBase::valuePropertyKey",
    "ShaderInputVec2Base::xPropertyKey",
    "ShaderInputVec2Base::yPropertyKey",
    "ShaderInputVec3Base::xPropertyKey",
    "ShaderInputVec3Base::yPropertyKey",
    "ShaderInputVec3Base::zPropertyKey",
    "ShaderInputVec4Base::xPropertyKey",
    "ShaderInputVec4Base::yPropertyKey",
    "ShaderInputVec4Base::zPropertyKey",
    "ShaderInputVec4Base::wPropertyKey",
    "ShaderInputColorBase::colorValuePropertyKey",
    "ShaderInputBoolBase::valuePropertyKey",
    "ShaderInputIntBase::valuePropertyKey",
    "ShaderInputImageBase::assetIdPropertyKey",
    "ShaderInputVideoBase::assetIdPropertyKey",
    "ShaderPassBase::shaderAssetIdPropertyKey",
    "ShaderPassBase::passOrderPropertyKey",
    "ShaderPassBase::resolutionScalePropertyKey",
    "ShaderPassBase::hasFeedbackPropertyKey",
    "Model3dAssetBase::sourceKeyPropertyKey",
    "Model3dAssetBase::contentTypePropertyKey",
    "Model3dBase::modelAssetIdPropertyKey",
    "Model3dBase::yawPropertyKey",
    "Model3dBase::pitchPropertyKey",
    "Model3dBase::distancePropertyKey",
    "Model3dBase::fovPropertyKey",
    "Model3dBase::orbitEnabledPropertyKey",
    "Model3dBase::autoRotateSpeedPropertyKey",
    "Model3dBase::environmentPresetPropertyKey",
    "Model3dBase::exposurePropertyKey",
    "Model3dBase::toneMappingPropertyKey",
    "Model3dBase::animationClipPropertyKey",
    "Model3dBase::animationTimePropertyKey",
    "Model3dBase::pausedPropertyKey",
    "Model3dBase::shadowPropertyKey",
    "Scene3dBase::scriptAssetIdPropertyKey",
    "Scene3dBase::pausedPropertyKey",
    "Scene3dBase::timeScalePropertyKey",
    "Scene3dBase::environmentPresetPropertyKey",
    "Scene3dBase::exposurePropertyKey",
    "Scene3dBase::toneMappingPropertyKey",
    "Scene3dBase::shadowModePropertyKey",
    "Scene3dBase::resolutionScalePropertyKey",
    "Scene3dBase::reduceMotionPolicyPropertyKey",
    "Scene3dEventSlotBase::payloadKindPropertyKey",
    "ScriptInputModel3dBase::assetIdPropertyKey",
    "ScriptInputMaterial3dBase::assetIdPropertyKey",
    "StateMachineListenerBase::targetIdPropertyKey",
    "ListenerInputTypeBase::listenerTypeValuePropertyKey",
    "SemanticInputBase::actionTypePropertyKey",
    "ListenerFireEventBase::eventIdPropertyKey",
    "LayoutCssStyleBase::displayPropertyKey",
    "LayoutCssStyleBase::boxSizingPropertyKey",
    "LayoutCssStyleBase::flexDirectionPropertyKey",
    "SemanticDataBase::rolePropertyKey",
    "SemanticDataBase::labelPropertyKey",
    "SemanticDataBase::traitFlagsPropertyKey",
    "SemanticDataBase::stateFlagsPropertyKey",
    "SemanticDataBase::isDisabledPropertyKey",
    "SemanticDataBase::isHiddenPropertyKey",
    "SemanticDataBase::isCheckedPropertyKey",
    "SemanticDataBase::valuePropertyKey",
    "NestedArtboardBase::artboardIdPropertyKey",
    "NestedAnimationBase::animationIdPropertyKey",
    "NestedInputBase::inputIdPropertyKey",
    "NestedNumberBase::nestedValuePropertyKey",
    "TransitionInputConditionBase::inputIdPropertyKey",
    "ArtboardComponentListBase::rowArtboardIdPropertyKey",
    "ArtboardComponentListBase::isPageRowsPropertyKey",
    "KeyedRowArtboardBase::artboardIdPropertyKey",
    "LayoutCssStyleBase::overflowXPropertyKey",
    "LayoutCssStyleBase::overflowYPropertyKey",
    "LayoutCssStyleBase::pressablePropertyKey",
    "LayoutCssStyleBase::hapticPreparePropertyKey",
    "DraggableConstraintBase::directionValuePropertyKey",
    "ScrollConstraintBase::thresholdPropertyKey",
    "ScrollConstraintBase::physicsIdPropertyKey",
    "TextInputBase::textPropertyKey",
    "TextInputBase::multilinePropertyKey",
    "TextInputBase::maxCharactersPropertyKey",
    "TextInputBase::obscuredPropertyKey",
    "FocusDataBase::focusFlagsPropertyKey",
    "KeyboardInputBase::keyTypePropertyKey",
    "KeyboardInputBase::keyPhasePropertyKey",
    "KeyboardInputBase::modifiersPropertyKey",
    "NodeBase::xPropertyKey",
    "NodeBase::yPropertyKey",
    "TransformComponentBase::rotationPropertyKey",
    "TransformComponentBase::scaleXPropertyKey",
    "TransformComponentBase::scaleYPropertyKey",
    "PointsCommonPathBase::isClosedPropertyKey",
    "PathBase::pathFlagsPropertyKey",
    "PathBase::isHolePropertyKey",
    "VertexBase::xPropertyKey",
    "VertexBase::yPropertyKey",
    "CubicDetachedVertexBase::inRotationPropertyKey",
    "CubicDetachedVertexBase::inDistancePropertyKey",
    "CubicDetachedVertexBase::outRotationPropertyKey",
    "CubicDetachedVertexBase::outDistancePropertyKey",
    "FillBase::fillRulePropertyKey",
    "StrokeBase::thicknessPropertyKey",
    "StrokeBase::capPropertyKey",
    "StrokeBase::joinPropertyKey",
    "StrokeBase::transformAffectsStrokePropertyKey",
    "ClippingShapeBase::sourceIdPropertyKey",
    "ClippingShapeBase::fillRulePropertyKey",
    "InterpolatingKeyFrameBase::interpolatorIdPropertyKey",
    "StateTransitionBase::interpolatorIdPropertyKey",
    "AnimationStateBase::animationIdPropertyKey",
    "StateMachineComponentBase::namePropertyKey",
    "StateMachineFireEventBase::eventIdPropertyKey",
    "EventBase::triggerPropertyKey",
    "LayoutComponentBase::clipPropertyKey",
    "LayoutCssStyleBase::flightKeyPropertyKey",
    "LiveFlightBase::keyPropertyKey",
    "LiveFlightBase::sizeModePropertyKey",
    "LiveFlightBase::progressPropertyKey",
    "LiveFlightBase::fadePropertyKey",
    "LiveFlightBase::cornerTopLeftPropertyKey",
    "LiveFlightBase::cornerTopRightPropertyKey",
    "LiveFlightBase::cornerBottomRightPropertyKey",
    "LiveFlightBase::cornerBottomLeftPropertyKey",
    "LiveFlightBase::filterBlurPropertyKey",
    "LiveFlightBase::backdropBlurPropertyKey",
    "LiveStepBase::namePropertyKey",
    "LiveStepBase::fromArtboardPropertyKey",
    "LiveStepBase::toArtboardPropertyKey",
    "LiveStepBase::flightAnimationIdPropertyKey",
    "LiveStepUnitBase::incomingUnitKeyPropertyKey",
    "LiveStepUnitBase::outgoingUnitKeyPropertyKey",
    "LiveStepUnitBase::incomingFlightKeyPropertyKey",
    "LiveStepUnitBase::outgoingFlightKeyPropertyKey",
    "LiveStepUnitBase::transfersPropertyKey",
    "PropertyTransitionBase",
    "PropertyTransitionBase::propertyKeyPropertyKey",
    "PropertyTransitionBase::durationPropertyKey",
    "PropertyTransitionBase::delayPropertyKey",
    "PropertyTransitionBase::interpolatorIdPropertyKey",
    "PropertyTransitionBase::reduciblePropertyKey",
    "AnimationFollowBase",
    "AnimationBase::namePropertyKey",
    "AnimationFollowBase::animationIdPropertyKey",
    "AnimationFollowBase::sourceIdPropertyKey",
    "AnimationFollowBase::axisPropertyKey",
    "AnimationFollowBase::rangeUnitPropertyKey",
    "AnimationFollowBase::rangeStartPropertyKey",
    "AnimationFollowBase::rangeEndPropertyKey",
    "DragSourceBase",
    "DragSourceBase::axisPropertyKey",
    "DragSourceBase::armedPositivePropertyKey",
    "DragSourceBase::armedNegativePropertyKey",
    "DragSourceBase::travelPropertyKey",
    "CubicEaseInterpolatorBase",
    "CubicValueInterpolatorBase",
    "CubicInterpolatorBase::x1PropertyKey",
    "CubicInterpolatorBase::y1PropertyKey",
    "CubicInterpolatorBase::x2PropertyKey",
    "CubicInterpolatorBase::y2PropertyKey",
    "SpringInterpolatorBase",
    "SpringInterpolatorBase::bouncePropertyKey",
    "SpringInterpolatorBase::stiffnessPropertyKey",
    "SpringInterpolatorBase::dampingPropertyKey",
    "SpringInterpolatorBase::massPropertyKey",
    "ElasticInterpolatorBase",
    "ElasticInterpolatorBase::easingValuePropertyKey",
    "ElasticInterpolatorBase::amplitudePropertyKey",
    "ElasticInterpolatorBase::periodPropertyKey",
    "CustomPropertyNumberBase",
    "CustomPropertyNumberBase::propertyValuePropertyKey",
    "CustomPropertyBooleanBase",
    "CustomPropertyBooleanBase::propertyValuePropertyKey",
    "CustomPropertyStringBase",
    "CustomPropertyStringBase::propertyValuePropertyKey",
    "LinearAnimationBase",
    "LinearAnimationBase::fpsPropertyKey",
    "LinearAnimationBase::durationPropertyKey",
    "LinearAnimationBase::speedPropertyKey",
    "LinearAnimationBase::loopValuePropertyKey",
    "LinearAnimationBase::workStartPropertyKey",
    "LinearAnimationBase::workEndPropertyKey",
    "LinearAnimationBase::enableWorkAreaPropertyKey",
    "LinearAnimationBase::quantizePropertyKey",
    "KeyedObjectBase",
    "KeyedObjectBase::objectIdPropertyKey",
    "KeyedPropertyBase",
    "KeyedPropertyBase::propertyKeyPropertyKey",
    "KeyFrameBase::framePropertyKey",
    "InterpolatingKeyFrameBase::interpolationTypePropertyKey",
    "KeyFrameDoubleBase",
    "KeyFrameDoubleBase::valuePropertyKey",
    "KeyFrameColorBase",
    "KeyFrameColorBase::valuePropertyKey",
    "KeyFrameUintBase",
    "KeyFrameUintBase::valuePropertyKey",
];

impl Keys {
    /// Every key of [`NAMES`] and of [`PROPERTIES`] from the engine's
    /// registry, or the first name it does not have.
    pub(crate) fn find() -> Result<Keys, &'static str> {
        // The engine's registry and this file's names are static process-wide
        // tables; build the lookup map once per process.
        static CACHED: OnceLock<Result<BTreeMap<&'static str, u16>, &'static str>> = OnceLock::new();
        CACHED
            .get_or_init(|| {
                let mut wanted_set: HashMap<&'static str, &'static str> = HashMap::new();
                for name in NAMES.iter().copied() { // unmetered: fixed static table, built once per process
                    wanted_set.insert(name, name);
                }
                for property in PROPERTIES { // unmetered: fixed static table, built once per process
                    for aim in property.aims { // unmetered: fixed static table, built once per process
                        wanted_set.insert(aim.key, aim.key);
                    }
                }
                let mut keys = BTreeMap::new();
                for &(name, key) in EXTENDED_KEY_ENTRIES { // unmetered: fixed static table, built once per process
                    keys.insert(name, key);
                }
                // unmetered: static engine registry, built once per process
                let types = rive_compiler_core::all_type_registry_entries().into_iter().map(|entry| (entry.symbol, entry.key));
                // unmetered: static engine registry, built once per process
                let properties = rive_compiler_core::all_property_registry_entries().into_iter().map(|entry| (entry.symbol, entry.key));
                for (symbol, key) in types.chain(properties) { // unmetered: static engine registry, built once per process
                    if let Some(&name) = wanted_set.get(symbol.as_str()) {
                        keys.insert(name, key);
                    }
                }
                // unmetered: fixed static tables, built once per process
                let missing = NAMES.iter().copied().chain(PROPERTIES.iter().flat_map(|property| property.aims.iter().map(|aim| aim.key))).find(|name| !keys.contains_key(*name));
                match missing {
                    Some(missing) => Err(missing),
                    None => Ok(keys),
                }
            })
            .as_ref()
            .map(|keys| Keys { keys })
            .map_err(|missing| *missing)
    }

    /// The key named `name`, one of [`NAMES`] or of [`PROPERTIES`]; 0,
    /// which names nothing, for any other.
    pub(crate) fn get(&self, name: &str) -> u16 {
        self.keys.get(name).copied().unwrap_or(0)
    }

    /// The key the engine's registry gives `symbol`, a type
    /// (`TextModifierGroupBase`) or a property
    /// (`TextModifierGroupBase::opacityPropertyKey`), when it has one: the
    /// objects a library's tags make, which the library's own text names
    /// ([`crate::checked::TagDecl`]).
    pub(super) fn engine(symbol: &str) -> Option<u16> {
        static REGISTRY: OnceLock<HashMap<String, u16>> = OnceLock::new();
        let table = REGISTRY.get_or_init(|| {
            let types = rive_compiler_core::all_type_registry_entries();
            let properties = rive_compiler_core::all_property_registry_entries();
            let mut map = HashMap::new();
            for entry in types { // unmetered: static engine registry, built once per process
                map.entry(entry.symbol).or_insert(entry.key);
            }
            for entry in properties { // unmetered: static engine registry, built once per process
                map.entry(entry.symbol).or_insert(entry.key);
            }
            map
        });
        table.get(symbol).copied()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::panic)]
    use super::*;

    /// A property any record of which holds a number or a color between
    /// two values eases under a transition that covers it: it is in the
    /// one table of what eases ([`words::EASED`]), or `transition="all …"`
    /// would leave it landing at once with no word to say so. A
    /// placeholder's color is placed by the checker, never written.
    #[test]
    fn every_property_with_a_value_between_two_eases() {
        for property in PROPERTIES.iter().filter(|property| {
            property.name != words::PLACEHOLDER_COLOR
                && !words::ACTIVE_KEYS.contains(&property.name)
                && !words::app::HOVER_KEYS.contains(&property.name)
                && property.name != words::app::FOCUS_RING_COLOR
        }) {
            if property.aims.iter().any(|aim| super::super::scene::eases_kind(aim.kind)) {
                assert!(words::eased(property.name).is_some(), "`{}` has a value between two and is not in `words::EASED`", property.name);
            }
        }
    }

    #[test]
    fn every_name_the_records_use_is_one_of_the_engine() {
        let keys = Keys::find().expect("every key");
        for property in PROPERTIES {
            for aim in property.aims {
                assert_ne!(keys.get(aim.key), 0, "{}", aim.key);
            }
        }
    }

    /// Every property the checker takes has its records, and no other,
    /// but `padding`, `margin` and `border-radius`, which the checker
    /// places as their four longhands: each longhand has its records, and
    /// the three shorthands none of their own.
    #[test]
    fn every_property_the_checker_takes_has_its_records() {
        // A text's `font-family` and `font-style` are its face, which the
        // checker chooses and the scene names as an asset, and its `font`
        // is its `font-size` and `font-weight`, which the checker gives it:
        // they have no records of the look.
        // A `transition` is records of its own beside each target it eases
        // (`scene::Emit::transitions`), no property of the look.
        let face = [words::FONT, words::FONT_FAMILY, words::FONT_STYLE, words::TRANSITION];
        let expand_only = ["padding", "margin"];
        let taken: Vec<&str> = words::LOOK.iter().map(|(name, _)| *name).filter(|name| !expand_only.contains(name) && !face.contains(name)).collect();
        // A placeholder's color and a style's `:active`/`:hover`/`:focus-visible`
        // looks are placed by the checker, never written directly.
        let drawn: Vec<&str> = PROPERTIES
            .iter()
            .map(|property| property.name)
            .filter(|name| {
                *name != words::PLACEHOLDER_COLOR
                    && !words::ACTIVE_KEYS.contains(name)
                    && !words::app::HOVER_KEYS.contains(name)
                    && *name != words::app::FOCUS_RING_COLOR
            })
            .collect();
        assert_eq!(taken, drawn);
        assert_eq!(drawn.len(), 78);
        for name in face {
            assert!(property(name).is_none(), "`{name}` has no records of its own");
        }
        for shorthand in expand_only {
            let parts = words::longhands(shorthand).expect("its longhands");
            assert!(words::LOOK.iter().any(|(name, _)| *name == shorthand), "`{shorthand}` is written");
            assert!(property(shorthand).is_none(), "`{shorthand}` has no records of its own");
            assert!(parts.iter().all(|part| property(part).is_some_and(|property| property.aims.len() == 2)), "each part of `{shorthand}`, in points and as a percent");
        }
    }
}
