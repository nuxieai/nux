#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 201;

/// PROPOSED: a parameter with no type anywhere but a `source` or `send`
/// line the host answers.
pub const PARAMETER_TYPE_MISSING: Kind = Kind {
    id: "parameter.type_missing",
    unit: Unit::Place,
    rule: "A parameter's type is left out only on a `source` or `send` line the host answers.",
    fix: "Write the type.",
    wrong: wrong(main!("\
fn double(n): number = n * 2

component App
"), "n", 1, Stage::Checking),
    right: main!("\
fn double(n: number): number = n * 2

component App
"),
};
