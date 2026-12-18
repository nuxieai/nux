#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 181;
pub(crate) const READER: bool = true;

/// The id for indentation that is not two spaces a level, and a line
/// nested under one that takes nothing beneath it.
pub const SYNTAX_BAD_INDENT: Kind = Kind {
    id: "syntax.bad_indent",
    unit: Unit::File,
    rule: "Each level is indented two spaces, with no tabs, one level beneath the line that holds it, and only a line that holds lines beneath it has any indented under it.",
    fix: "Indent by two spaces a level, and nest a line only under one that holds lines beneath it.",
    wrong: wrong(main!("\
component App
   state count = 1
"), "state count = 1", 0, Stage::Checking),
    right: main!("\
component App
  state count = 1
"),
};
