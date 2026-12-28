#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 238;
pub(crate) const WRITTEN: &[&str] = &["ValueNeeded", "ComparedNeedsSome"];

/// A plain value where an option is wanted, `picked = \"annual\"`, or an
/// option compared with a plain value, `picked == \"annual\"`.
pub const OPTION_VALUE_NEEDED: Kind = Kind {
    id: "option.value_needed",
    unit: Unit::Place,
    rule: "An `option<T>` is compared with `some(value)` or `none`, and plain values beside an option in an untyped list, `if`, or `match` are written `some(value)`: `picked == some(\"annual\")`.",
    fix: "Write the value as `some(value)`.",
    wrong: wrong(main!("\
component App
  state picked: option<string> = none
  derive annual = picked == \"annual\"
"), "\"annual\"", 0, Stage::Checking),
    right: main!("\
component App
  state picked: option<string> = none
  derive annual = picked == some(\"annual\")
"),
};
