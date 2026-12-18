#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 10;
pub(crate) const AT_EACH_PLACE: bool = true;
pub(crate) const WRITTEN: &[&str] = &["MapWritten", "NotAType", "MapKey", "NameNotType"];

pub const TYPE_UNKNOWN: Kind = Kind {
    id: "type.unknown",
    unit: Unit::Place,
    rule: "A type is `number`, `boolean`, `string`, `duration` or `moment`, a `shape` in reach, a set of text values written in place, `enum<\"low\", \"high\">`, or one built from them with `T[]`, `option<T>` and `map(…)` keyed by an `enum<…>`.",
    fix: "Use a built-in type or a `shape` in reach, or write the values it holds inside `enum<` and `>`, each in quotes.",
    wrong: wrong(main!("\
component App
  state count: integer = 1
"), "integer", 0, Stage::Checking),
    right: main!("\
component App
  state count: number = 1
"),
};
