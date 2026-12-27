#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 79;
pub(crate) const READER: bool = true;

/// `persist` on a `resource`, of either form.
pub const PERSIST_RESOURCE: Kind = Kind {
    id: "persist.resource",
    unit: Unit::Place,
    rule: "`persist` marks a `state`. A `resource` is asked of a source or handed in by a host, and is asked or handed in again.",
    fix: "Remove `persist`. To save an answer, store it in a root `state` marked `persist`.",
    wrong: wrong(main!("\
shape Year
  minutes: number

resource year: Year  persist  needs server

component App
"), "persist", 0, Stage::Checking),
    right: main!("\
shape Year
  minutes: number

resource year: Year  needs server

component App
"),
};
