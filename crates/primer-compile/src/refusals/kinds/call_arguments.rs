#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 244;
pub(crate) const AT_EACH_PLACE: bool = true;
pub(crate) const WRITTEN: &[&str] = &["SourceHandedMore", "ShapeUnnamedField", "ShapeFieldTwice", "ShapeNeedsOne", "ShapeNeedsMany", "OverflowFixed", "UnsetCustomerMany", "UnknownParameter", "GivenTwiceInOrder", "GivenTwice", "NeedsOne", "NeedsMany", "InOrderCount", "InOrderNamed", "Alone", "DoTakesValues", "RowUnnamedValue", "ByName", "FoldIntoShape", "RouterCallArguments"];

/// PROPOSED: a call, a request or a route's row that hands over other values
/// than its declaration takes: too many in order, one given twice, one
/// left out, or one unnamed where a name is needed.
pub const CALL_ARGUMENTS: Kind = Kind {
    id: "call.arguments",
    unit: Unit::Place,
    rule: "A call, and a row of the stack, hand over exactly what is declared: values in order, then each other by its name, each once, with none that is needed left out.",
    fix: "Hand over the values it takes, each once: in order, or by name.",
    wrong: wrong(main!("\
fn double(n: number): number = n * 2

component App
  derive four = double(2, 3)
"), "3", 0, Stage::Checking),
    right: main!("\
fn double(n: number): number = n * 2

component App
  derive four = double(2)
"),
};
