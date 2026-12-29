#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 15;
pub(crate) const WRITTEN: &[&str] = &["MatchSubject", "StackMatch"];

/// A `match` on a value that is not an `option<T>`, closed `enum<…>`, `string`, or `number`.
pub const MATCH_SUBJECT: Kind = Kind {
    id: "match.subject",
    unit: Unit::Place,
    rule: "A `match` takes an `option<T>` (with `case some(v)` and `case none`), a closed `enum<…>` (covering every value), or a `string` / `number` (ending with `case _`). To choose by any other value, compare it: `if` and `else if` in an action or a view, `cond ? a : b` inside a value, and beneath the root's `for` over the stack, a line `if e.name == \"paywall\"` for each page.",
    fix: "Choose by comparing the value: `if` and `else if` lines in an action or a view, and `?` and `:` inside a value.",
    wrong: wrong(main!("\
component App
  state active = true
  derive label = match active { case true => \"on\", case false => \"off\" }
"), "active", 1, Stage::Checking),
    right: main!("\
component App
  state active = true
  derive label =
    active ? \"on\" : \"off\"
"),
};
