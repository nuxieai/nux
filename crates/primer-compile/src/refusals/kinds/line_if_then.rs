#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 196;
pub(crate) const READER: bool = true;
pub(crate) const WRITTEN: &[&str] = &["IfThenLine"];

/// PROPOSED: an `if` line of an action or a view with `then` and what runs
/// or shows after it on the same line.
pub const LINE_IF_THEN: Kind = Kind {
    id: "line.if_then",
    unit: Unit::Place,
    rule: "In an action and a view, `if` is a block: its line holds only the condition, what runs or shows when it holds is indented beneath it, and `else` is a line of its own. A choice between two values, inside a value, is written `c ? a : b`.",
    fix: "Write each branch on a line of its own, indented beneath the `if`, with `else` on a line of its own between them.",
    wrong: wrong(main!("\
component App
  state seen = false
  action open
    if seen then exit else mark
  action mark
    seen = true
"), "then exit else mark", 0, Stage::Checking),
    right: main!("\
component App
  state seen = false
  action open
    if seen
      exit
    else
      mark
  action mark
    seen = true
"),
};
