#[allow(unused_imports)]
use primer_plan::property::words::{CHANGE, ITALIC, SUBMIT, VALUE};
#[allow(unused_imports)]
use super::super::*;

pub(crate) const ORDER: u32 = 5;

/// `border-radius`: one to four corner radii (top-left, top-right,
/// bottom-right, bottom-left), placed as its four corner longhands.
pub(crate) const BORDER_RADIUS: &str = "border-radius";

/// The words `border-style` and its sides take, in quotes.
pub(crate) const BORDER_STYLES: &[&str] = &["solid", "dashed", "dotted", "none"];

/// Each side's border width, in the order top, right, bottom, left.
pub(crate) const BORDER_WIDTH_SIDES: [&str; 4] = ["border-top-width", "border-right-width", "border-bottom-width", "border-left-width"];

/// Each side's border color, in the order top, right, bottom, left.
pub(crate) const BORDER_COLOR_SIDES: [&str; 4] = ["border-top-color", "border-right-color", "border-bottom-color", "border-left-color"];

/// Each side's border style, in the order top, right, bottom, left.
pub(crate) const BORDER_STYLE_SIDES: [&str; 4] = ["border-top-style", "border-right-style", "border-bottom-style", "border-left-style"];

/// Each corner's radius, in the order top-left, top-right, bottom-right, bottom-left.
pub(crate) const BORDER_RADIUS_CORNERS: [&str; 4] = ["border-top-left-radius", "border-top-right-radius", "border-bottom-right-radius", "border-bottom-left-radius"];

pub(crate) const LOOK: &[(&str, Takes)] = &[
    (BORDER_RADIUS, Takes::Sides(Sign::AtLeastZero)),
    ("border-top-left-radius", Takes::Length(Sign::AtLeastZero)),
    ("border-top-right-radius", Takes::Length(Sign::AtLeastZero)),
    ("border-bottom-right-radius", Takes::Length(Sign::AtLeastZero)),
    ("border-bottom-left-radius", Takes::Length(Sign::AtLeastZero)),
    ("border-width", Takes::BorderWidths),
    ("border-top-width", Takes::Points(Sign::AtLeastZero)),
    ("border-right-width", Takes::Points(Sign::AtLeastZero)),
    ("border-bottom-width", Takes::Points(Sign::AtLeastZero)),
    ("border-left-width", Takes::Points(Sign::AtLeastZero)),
    ("border-color", Takes::BorderColors),
    ("border-top-color", Takes::Color),
    ("border-right-color", Takes::Color),
    ("border-bottom-color", Takes::Color),
    ("border-left-color", Takes::Color),
    ("border-style", Takes::BorderStyles),
    ("border-top-style", Takes::Keyword(BORDER_STYLES)),
    ("border-right-style", Takes::Keyword(BORDER_STYLES)),
    ("border-bottom-style", Takes::Keyword(BORDER_STYLES)),
    ("border-left-style", Takes::Keyword(BORDER_STYLES)),
];

pub(crate) const EXTRA_STYLE_PROPERTIES: &[&str] = &["border", "border-top", "border-right", "border-bottom", "border-left"];
