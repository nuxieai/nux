#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 50;

/// An `image` of a file of the folder that is no picture the phone
/// reads: a font, or any other file, or a file named as a picture whose
/// header gives no size; or a `font`'s file that is no TTF or OTF file,
/// by [`crate::words::FACE_SUFFIXES`]. Refused at its path. Its rule is
/// PROPOSED where it says a `font`'s files.
pub const ASSET_KIND: Kind = Kind {
    id: "asset.kind",
    unit: Unit::Place,
    rule: "An `image` or a `video`'s `poster` shows a PNG, JPEG or WebP file, a `video` plays an MP4, MOV or WebM file, a `canvas` runs a `.luau` script and `.wgsl` shaders, and a `font` names a TTF or OTF file.",
    fix: "Name a file of that kind.",
    wrong: wrong_with(MAIN_BRAND, PICTURES, "\"assets/brand.ttf\"", 0, Stage::Checking),
    right: MAIN_HERO,
};
