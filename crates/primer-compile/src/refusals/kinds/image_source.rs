#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 42;

/// An `image` whose content is neither quoted text nor the `.address` of a
/// picture a model made: a non-asset value, a `Picture` value itself, a
/// template, or nothing. Refused at the content, or at the tag when it has none.
pub const IMAGE_SOURCE: Kind = Kind {
    id: "image.source",
    unit: Unit::Place,
    rule: "An `image` shows a file in the Experience's folder named in quotes by its path (`image \"assets/hero.jpg\"`), or the address of a picture a model made (`image lake.address`).",
    fix: "Name a file in the folder in quotes, or pass the `.address` of a picture a model made. To show one of several pictures, write an `image` for each under an `if`.",
    wrong: wrong_with(MAIN_VALUE, PICTURES, "hero", 0, Stage::Checking),
    right: MAIN_HERO,
};
