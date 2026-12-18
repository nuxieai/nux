#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 197;
pub(crate) const READER: bool = true;
pub(crate) const WRITTEN: &[&str] = &["IfThenValue"];

/// PROPOSED: a value written with `if`, `then` and `else`.
pub const VALUE_IF_THEN: Kind = Kind {
    id: "value.if_then",
    unit: Unit::Place,
    rule: "A choice between two values is written `condition ? one : other`: the value before `:` when the condition is true, the value after it when it is false, and both have one type. `if` starts a block, on a line of its own in an action or a view.",
    fix: "Write the condition, `?`, the value when it is true, `:`, and the value when it is false: `lit ? \"on\" : \"off\"`.",
    wrong: wrong(main!("\
component App
  state lit = true
  derive word = if lit then \"on\" else \"off\"
"), "then", 0, Stage::Checking),
    right: main!("\
component App
  state lit = true
  derive word = lit ? \"on\" : \"off\"
"),
};
