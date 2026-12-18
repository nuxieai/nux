#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 222;
pub(crate) const READER: bool = true;

/// PROPOSED: an expression or a type that nests deeper than
/// [`crate::limits::MAX_DEPTH`].
pub const LIMIT_DEPTH: Kind = Kind {
    id: "limit.depth",
    unit: Unit::Place,
    rule: "An expression or a type nests at most 128 levels deep.",
    fix: "Work part of it out in a `derive` of its own, and read that.",
    wrong: wrong(main!("\
component App
  derive d = ((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((1))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))
"), "(", 64, Stage::Checking),
    right: main!("\
component App
  derive d = (1)
"),
};
