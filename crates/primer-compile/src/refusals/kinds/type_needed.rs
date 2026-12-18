#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 230;

/// PROPOSED: a value that does not say its own type, where its place gives
/// none.
pub const TYPE_NEEDED: Kind = Kind {
    id: "type.needed",
    unit: Unit::Place,
    rule: "An empty list and `none` do not say their type, so they stand only where their place gives one: write the type where it is declared, `state items: number[] = []`.",
    fix: "Write the type where it is declared: `state items: number[] = []`.",
    wrong: wrong(main!("\
component App
  state items = []
"), "[]", 0, Stage::Checking),
    right: main!("\
component App
  state items: number[] = []
"),
};
