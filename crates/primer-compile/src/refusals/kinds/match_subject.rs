#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 15;
pub(crate) const WRITTEN: &[&str] = &["MatchSubject", "StackMatch"];

/// A `match` on a value that is neither an `option<T>` nor a closed `enum<…>`.
pub const MATCH_SUBJECT: Kind = Kind {
    id: "match.subject",
    unit: Unit::Place,
    rule: "A `match` takes an `option<T>` (with `case some(v)` and `case none`) or a closed `enum<…>` (covering every value). To choose by any other value, compare it: `if plan == \"annual\"` and `else if` in an action or a view, `plan == \"annual\" ? annual_product : monthly_product` inside a value, and beneath the root's `for` over the stack, a line `if e.name == \"paywall\"` for each page.",
    fix: "Choose by comparing the value: `if` and `else if` lines in an action or a view, and `?` and `:` inside a value.",
    wrong: wrong(main!("\
component App
  state plan: string = \"annual\"
  derive label = match plan { case \"annual\" => \"yearly\", case else => \"other\" }
"), "plan", 1, Stage::Checking),
    right: main!("\
component App
  state plan: string = \"annual\"
  derive label =
    plan == \"annual\" ? \"yearly\" : \"other\"
"),
};
