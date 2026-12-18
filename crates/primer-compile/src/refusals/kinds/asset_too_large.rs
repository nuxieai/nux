#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 51;

/// A file an `image` shows, or a font's file a text draws in, that is
/// larger than the phone takes: more than
/// [`crate::limits::MAX_ASSET_BYTES`], more than
/// [`crate::limits::MAX_PICTURE_SIDE`] pixels on a side or
/// [`crate::limits::MAX_PICTURE_PIXELS`] in all, or the one that takes
/// the views' files past [`crate::limits::MAX_ASSETS_BYTES`] together.
/// Refused at its path.
pub const ASSET_TOO_LARGE: Kind = Kind {
    id: "asset.too_large",
    unit: Unit::Place,
    rule: "A file a view shows is at most 32 MB, the files an Experience's views show together at most 128 MB, and a picture at most 8,192 pixels on a side and 16,777,216 pixels in all.",
    fix: "Use a smaller file: save the picture at the size it is shown, or keep only the letters the font needs.",
    wrong: wrong_with(MAIN_PANORAMA, WIDE_PICTURE, "\"assets/panorama.jpg\"", 0, Stage::Checking),
    right: MAIN_HERO,
};
