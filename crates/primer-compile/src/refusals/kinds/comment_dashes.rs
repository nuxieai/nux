#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 153;
pub(crate) const READER: bool = true;

/// PROPOSED: no document has an id for two dashes written together in
/// code: a line that starts with `--`, or `--` after code, as a note or as
/// a minus of a negative. `--` is never legal; a comment starts with `//`
/// (UNIV-6445, UNIV-6496).
pub const COMMENT_DASHES: Kind = Kind {
    id: "comment.dashes",
    unit: Unit::Place,
    rule: "A comment starts with `//`, never `--`. Two dashes written together are never a minus of a negative either: that is written `a - -b`.",
    fix: "Start a comment with `//`, on a line of its own above what it describes. For a minus of a negative, put a space between the dashes: `a - -b`.",
    wrong: wrong(main!("\
component App
  -- how many
  state count = 1
"), "-- how many", 0, Stage::Checking),
    right: main!("\
component App
  // how many
  state count = 1
"),
};
