#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 100;

/// PROPOSED: a type whose deepest value is more levels deep than
/// [`primer_plan::limits::MAX_VALUE_DEPTH`], counted as the machine counts a
/// value, declared or worked out from a value (the checker), or held one
/// level deeper than its type where the machine wraps it: the record of
/// what a call is handed, an answer's `some`, a client `resource`'s `some`
/// (the emitter's typing layer).
pub const LIMIT_TYPE_NESTING: Kind = Kind {
    id: "limit.type_nesting",
    unit: Unit::Place,
    rule: "A value is at most 32 levels deep, and each list, map, shape and `option` around a value is a level: `option<number[]>` is three levels. What a call is handed, an answer and a `resource` each count one more.",
    fix: "Take levels out: drop an `option` or a shape that wraps one value.",
    wrong: wrong(main!("\
component App
  state grid: number[][][][][][][][][][][][][][][][][][][][][][][][][][][][][][][][] = []
"), "number[][][][][][][][][][][][][][][][][][][][][][][][][][][][][][][][]", 0, Stage::Checking),
    right: main!("\
component App
  state grid: number[][][][][][][][][][][][][][][][][][][][][][][][][][][][][][][] = []
"),
};
