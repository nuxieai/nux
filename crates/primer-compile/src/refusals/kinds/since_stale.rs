#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 249;

/// PROPOSED: a length of time from `since` used as it is now where it is
/// read again as time passes: a derive's or a condition's value held in a
/// list or a record, or handed on, which would keep the length of one
/// moment (`primer-plan`, `load_time`).
pub const SINCE_STALE: Kind = Kind {
    id: "since.stale",
    unit: Unit::Place,
    rule: "A `derive`, a task's `when` and a resource's `when` and what it asks with are read again as time passes, so a length of time from `since` in them is compared with a fixed length of time, or kept whole, never put in a list or a record or handed to a source, where it would keep the length of one moment.",
    fix: "Compare it with a fixed length of time where it is read, as in `away >= 3d`, and ask with the answer, or put it in a list or a record in an action, which reads it once.",
    wrong: wrong(main!("\
use app from \"nux/app\"

component App
  derive times = [match since(app.open) { case some(ago) => ago, case none => 0s }]
"), "[match since(app.open) { case some(ago) => ago, case none => 0s }]", 0, Stage::Writing),
    right: main!("\
component App
  derive times = [1d]
"),
};
