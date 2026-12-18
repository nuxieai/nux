#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 12;

pub const FN_RECURSIVE: Kind = Kind {
    id: "fn.recursive",
    unit: Unit::Place,
    rule: "A `fn` never calls itself, directly or through another `fn`: its value is worked out without a loop.",
    fix: "A `fn` does not call itself. Work the value out without the loop.",
    wrong: wrong(main!("\
fn countdown(n: number): number = countdown(n - 1)

component App
"), "countdown(n - 1)", 0, Stage::Checking),
    right: main!("\
fn countdown(n: number): number = n - 1

component App
"),
};
