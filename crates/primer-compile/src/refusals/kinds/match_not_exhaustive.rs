#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 14;

pub const MATCH_NOT_EXHAUSTIVE: Kind = Kind {
    id: "match.not_exhaustive",
    unit: Unit::Place,
    rule: "A `match` covers every case: both `case some(v)` and `case none` for an `option<T>`, every declared value of a closed `enum<…>`, or a trailing `case _` for `string` and `number`.",
    fix: "Add the missing case.",
    wrong: wrong(main!("\
component App
  state reason: option<string> = none
  derive label = match reason { case none => \"No reason given\" }
"), "match reason { case none => \"No reason given\" }", 0, Stage::Checking),
    right: main!("\
component App
  state reason: option<string> = none
  derive label = match reason { case some(reason) => reason, case none => \"No reason given\" }
"),
};
