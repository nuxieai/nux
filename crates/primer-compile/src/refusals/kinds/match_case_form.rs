#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 16;
pub(crate) const WRITTEN: &[&str] = &["CaseForm"];

/// A case of a `match` on an option written any way but `case some(v)`
/// or `case none`: with no `case`, as `else`, with `->` or `:` after it,
/// or naming a value.
pub const MATCH_CASE_FORM: Kind = Kind {
    id: "match.case_form",
    unit: Unit::Place,
    rule: "A `match` on an `option<T>` has two cases, `case some(v)` and `case none`. In a value each is followed by `=>` and what it gives; in an action or a view each stands alone on its line with its lines beneath it, or with `=>` and one line after it.",
    fix: "Write each case as `case some(v)` or `case none`, with `=>` and what it gives after it on its line, or its lines beneath it.",
    wrong: wrong(main!("\
component App
  state picked: option<string> = none
  state loud = false
  action pick
    match picked
      none -> loud = false
      case some(p) => loud = true
"), "none ->", 0, Stage::Checking),
    right: main!("\
component App
  state picked: option<string> = none
  state loud = false
  action pick
    match picked
      case none => loud = false
      case some(p) => loud = true
"),
};
