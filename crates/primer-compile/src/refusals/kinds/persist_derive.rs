#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 78;
pub(crate) const READER: bool = true;

/// `persist` on a `derive`, which is worked out from other values.
pub const PERSIST_DERIVE: Kind = Kind {
    id: "persist.derive",
    unit: Unit::Place,
    rule: "`persist` marks a `state`. A `derive` is worked out from other values, so it has nothing of its own to save.",
    fix: "Remove `persist`, and mark the root states the derive reads.",
    wrong: wrong(main!("\
component App
  state count = 0
  derive doubled = count * 2  persist
"), "persist", 0, Stage::Checking),
    right: main!("\
component App
  state count = 0
  derive doubled = count * 2
"),
};
