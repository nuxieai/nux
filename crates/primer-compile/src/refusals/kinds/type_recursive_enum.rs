#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 516;

pub const TYPE_RECURSIVE_ENUM: Kind = Kind {
    id: "type.recursive_enum",
    unit: Unit::Place,
    rule: "An `enum` never holds itself, directly or through a `shape` or another `enum`: refer to another record by holding its id.",
    fix: "Hold an id and look the other value up in a list.",
    wrong: wrong(main!("\
enum Tree
  leaf(value: string)
  node(child: Tree)

component App
"), "child: Tree", 0, Stage::Checking),
    right: main!("\
enum Tree
  leaf(value: string)
  node(child_id: string)

component App
"),
};
