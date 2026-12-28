#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 500;

pub const TYPE_RECURSIVE_ALIAS: Kind = Kind {
    id: "type.recursive_alias",
    unit: Unit::Place,
    rule: "A `type` alias is expanded at compile time and cannot refer to itself, directly or through another `type` alias.",
    fix: "Replace the cycle with a non-recursive type, or refer to records by an id field.",
    wrong: wrong(main!("\
type Node = option<Node>

component App
"), "Node", 1, Stage::Checking),
    right: main!("\
type Node = option<string>

component App
"),
};
