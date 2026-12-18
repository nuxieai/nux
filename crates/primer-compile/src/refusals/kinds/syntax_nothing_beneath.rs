#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 187;
pub(crate) const READER: bool = true;
pub(crate) const WRITTEN: &[&str] = &["CaseEmpty"];

/// PROPOSED: a line that holds what is written beneath it, left empty.
pub const SYNTAX_NOTHING_BENEATH: Kind = Kind {
    id: "syntax.nothing_beneath",
    unit: Unit::Place,
    rule: "A line that holds what is written beneath it is never left empty: a line ending in `=` holds its value, a `match` its cases, a case written alone on its line its lines or its element, a `test` its steps, a `keyframes` block its frames and a heading its frames.",
    fix: "Write what it holds, indented beneath it.",
    wrong: wrong(main!("\
component App
  state level: option<number> = none
  derive label =
    match level
"), "level", 1, Stage::Checking),
    right: main!("\
component App
  state level: option<number> = none
  derive label =
    match level
      case some(level) => \"set\"
      case none => \"unset\"
"),
};
