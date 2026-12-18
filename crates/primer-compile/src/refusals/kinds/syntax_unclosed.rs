#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 185;
pub(crate) const READER: bool = true;

/// PROPOSED: a quote or a template not closed on its line, or a bracket
/// never closed.
pub const SYNTAX_UNCLOSED: Kind = Kind {
    id: "syntax.unclosed",
    unit: Unit::Place,
    rule: "A quote and a template are closed on the line that opens them, and every bracket opened is closed.",
    fix: "Close it.",
    wrong: wrong(main!("\
component App
  state name = \"Ada
"), "\"Ada", 0, Stage::Checking),
    right: main!("\
component App
  state name = \"Ada\"
"),
};
