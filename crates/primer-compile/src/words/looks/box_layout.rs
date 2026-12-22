#[allow(unused_imports)]
use primer_plan::property::words::{CHANGE, ITALIC, SUBMIT, VALUE};
#[allow(unused_imports)]
use super::super::*;

pub(crate) const ORDER: u32 = 1;

pub(crate) const LOOK: &[(&str, Takes)] = &[
    ("width", Takes::Length(Sign::AtLeastZero)),
    ("height", Takes::Length(Sign::AtLeastZero)),
    ("padding", Takes::Sides(Sign::AtLeastZero)),
    ("padding-top", Takes::Length(Sign::AtLeastZero)),
    ("padding-right", Takes::Length(Sign::AtLeastZero)),
    ("padding-bottom", Takes::Length(Sign::AtLeastZero)),
    ("padding-left", Takes::Length(Sign::AtLeastZero)),
    ("margin", Takes::Sides(Sign::Any)),
    ("margin-top", Takes::Length(Sign::Any)),
    ("margin-right", Takes::Length(Sign::Any)),
    ("margin-bottom", Takes::Length(Sign::Any)),
    ("margin-left", Takes::Length(Sign::Any)),
    ("gap", Takes::Length(Sign::AtLeastZero)),
    ("row-gap", Takes::Length(Sign::AtLeastZero)),
    ("column-gap", Takes::Length(Sign::AtLeastZero)),
];

pub(crate) const EXTRA_STYLE_PROPERTIES: &[&str] = &["box-sizing"];
