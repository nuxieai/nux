#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 219;
pub(crate) const READER: bool = true;

/// PROPOSED: a name, or quoted text a test looks something up by, longer
/// than [`crate::limits::MAX_NAME_BYTES`].
pub const LIMIT_NAME_BYTES: Kind = Kind {
    id: "limit.name_bytes",
    unit: Unit::Place,
    rule: "A name, and quoted text a test looks something up by, is at most 128 bytes.",
    fix: "Give it a shorter name.",
    wrong: wrong(main!("\
component App
  state nnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnn = 1
"), "nnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnn", 0, Stage::Checking),
    right: main!("\
component App
  state count = 1
"),
};
