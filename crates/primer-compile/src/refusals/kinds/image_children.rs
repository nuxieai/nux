#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 43;

/// PROVISIONAL, waiting for approval: an `image` with lines beneath it.
/// Refused at its tag.
pub const IMAGE_CHILDREN: Kind = Kind {
    id: "image.children",
    unit: Unit::Place,
    rule: "An `image` holds nothing beneath it: it shows its picture.",
    fix: "To lay something over a picture, put the `image` and it in a `stack`.",
    wrong: wrong_with(MAIN_HOLDS, PICTURES, "image", 0, Stage::Checking),
    right: MAIN_STACKED,
};
