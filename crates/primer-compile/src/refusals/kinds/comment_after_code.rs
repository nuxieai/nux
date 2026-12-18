#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 152;
pub(crate) const READER: bool = true;

/// PROPOSED: no document has an id for a comment written after code on
/// the same line. A comment is a line of its own, `//` and its text, kept with what is below it (UNIV-6445).
pub const COMMENT_AFTER_CODE: Kind = Kind {
    id: "comment.after_code",
    unit: Unit::Place,
    rule: "A comment is a line of its own that starts with `//`, kept with the line below it; nothing follows code on its line.",
    fix: "Put the comment on a line of its own, above what it describes.",
    wrong: wrong(main!("\
component App
  state count = 1 // how many
"), "// how many", 0, Stage::Checking),
    right: main!("\
component App
  // how many
  state count = 1
"),
};
