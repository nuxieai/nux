#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 15;
pub(crate) const WRITTEN: &[&str] = &["MatchSubject", "StackMatch"];

/// A `match` on a value that is never `none`: an enum's, a boolean, text,
/// a number, or any other.
pub const MATCH_SUBJECT: Kind = Kind {
    id: "match.subject",
    unit: Unit::Place,
    rule: "A `match` takes apart a value that may be missing: its subject is an `option<T>`, with `case some(v)` and `case none`. To choose by a value, compare it: `if plan == \"annual\"` and `else if` in an action or a view, `plan == \"annual\" ? annual_product : monthly_product` inside a value, and beneath the root's `for` over the stack, a line `if e.name == \"paywall\"` for each page.",
    fix: "Choose by comparing the value: `if` and `else if` lines in an action or a view, and `?` and `:` inside a value.",
    wrong: wrong(main!("\
component App
  state plan: enum<\"annual\", \"monthly\"> = \"annual\"
  derive label = match plan { case \"annual\" => \"yearly\", case \"monthly\" => \"monthly\" }
"), "plan", 1, Stage::Checking),
    right: main!("\
component App
  state plan: enum<\"annual\", \"monthly\"> = \"annual\"
  derive label =
    plan == \"annual\" ? \"yearly\" : \"monthly\"
"),
};
