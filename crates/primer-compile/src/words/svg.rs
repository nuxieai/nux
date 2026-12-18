//! Inline SVG tags, paint attributes and geometry attributes.

use super::COLOR_PROPERTY;

/// The tag for a drawing written in the view: `svg viewBox="0 0 24 24"
/// width=24`, its parts on the lines beneath it (UNIV-7784).
pub(crate) const SVG: &str = "svg";

/// An `svg`'s `viewBox`: the left, top, width and height of the numbers
/// its parts are drawn in.
pub(crate) const VIEW_BOX: &str = "viewBox";

/// An `svg`'s `preserveAspectRatio`: how its `viewBox` fits its box.
pub(crate) const PRESERVE_ASPECT_RATIO: &str = "preserveAspectRatio";

/// A drawing's group: its parts beneath it, drawn together.
pub(crate) const SVG_GROUP: &str = "g";

/// The parts of a drawing, written under an `svg` or a `g`: a group, then
/// each shape SVG draws.
pub(crate) const SVG_PARTS: &[&str] = &[SVG_GROUP, "path", "circle", "ellipse", "rect", "line", "polyline", "polygon"];

/// Read under an `svg`, never drawn: a `title` directly under it names it
/// to a screen reader when it has no `label=`; a `desc` says more.
pub(crate) const SVG_TITLE: &str = "title";

pub(crate) const SVG_DESC: &str = "desc";

/// The attributes of a part's paint, each by SVG's name, which a part takes
/// and an `svg` or a `g` passes to the parts beneath it; `opacity` beside
/// them is a part's own ([`SVG_PART_OWN`]), and an `svg`'s is its box's.
pub(crate) const SVG_PAINT: &[&str] = &[
    "fill",
    "stroke",
    "stroke-width",
    "fill-opacity",
    "stroke-opacity",
    "fill-rule",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-dasharray",
    "stroke-dashoffset",
    COLOR_PROPERTY,
];

/// What every part takes beside its paint and its geometry: its opacity,
/// and how it is moved, about its origin.
pub(crate) const SVG_PART_OWN: &[&str] = &["opacity", "transform", "rotate", "scale", "translate", "transform-origin", "transform-box"];

/// Stroke-trim attributes accepted on stroked SVG shape parts (`TrimPathBase`):
/// `trim-start` and `trim-end` in `0..=1` (or `0%..=100%`) and `trim-offset`.
pub(crate) const SVG_TRIM: &[&str] = &["trim-start", "trim-end", "trim-offset"];

/// The geometry each part takes, by its tag: a `g` none.
pub(crate) fn svg_geometry(tag: &str) -> &'static [&'static str] {
    match tag {
        "path" => &["d"],
        "circle" => &["cx", "cy", "r"],
        "ellipse" => &["cx", "cy", "rx", "ry"],
        "rect" => &["x", "y", "width", "height", "rx", "ry"],
        "line" => &["x1", "y1", "x2", "y2"],
        "polyline" | "polygon" => &["points"],
        _ => &[],
    }
}

/// Every attribute any part takes, its geometry included: what a name a
/// part does not take is offered among.
pub(crate) const SVG_GEOMETRY: &[&str] = &["d", "cx", "cy", "r", "rx", "ry", "x", "y", "width", "height", "x1", "y1", "x2", "y2", "points"];
