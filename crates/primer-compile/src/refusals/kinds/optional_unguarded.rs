#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 13;
pub(crate) const AT_EACH_PLACE: bool = true;
pub(crate) const WRITTEN: &[&str] = &["MaybeCondition", "MaybeSpelled", "OptionalField", "OptionalIndex", "OptionalOperand"];

pub const OPTIONAL_UNGUARDED: Kind = Kind {
    id: "optional.unguarded",
    unit: Unit::Place,
    rule: "An `option<T>` may be `none`, so it stands where a `T` is needed only through a `match`: `case some(x)` reads the value.",
    fix: "Take it apart with `match x { case some(x) => …, case none => … }`, or with `match x` and its cases on their own lines in an action or a view.",
    wrong: wrong(main!("\
component App
  state picked: option<number> = none
  derive next = picked + 1
"), "picked", 1, Stage::Checking),
    right: main!("\
component App
  state picked: option<number> = none
  derive next = match picked { case some(picked) => picked + 1, case none => 1 }
"),
};
