#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 49;

/// A file an `image` names that is not among the folder's files handed
/// in, refused at its path. A path near one of them alone is given the
/// edit to it.
pub const ASSET_MISSING: Kind = Kind {
    id: "asset.missing",
    unit: Unit::Place,
    rule: "A file a program names is in the Experience's folder, written as its path from the folder: `assets/hero.jpg`.",
    fix: "Put the file in the folder at that path, or write the path of one that is there.",
    wrong: wrong_with(MAIN_PHOTO, PICTURES, "\"assets/photo.jpg\"", 0, Stage::Checking),
    right: MAIN_HERO,
};
