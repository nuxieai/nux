#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 248;

/// PROPOSED: two lengths of time from `since` combined, or one scaled,
/// negated or taken from a fixed length: the machine works out when a
/// value from `since` changes only for a fixed set of uses, and trips on
/// these (`primer-plan`, `load_time`).
pub const SINCE_COMBINED: Kind = Kind {
    id: "since.combined",
    unit: Unit::Place,
    rule: "A length of time from `since` grows as time passes. It is compared with a fixed length of time, or has a fixed one added to it or taken from it; two of them are never added, taken one from the other or compared, and one is never scaled, negated or taken from a fixed length.",
    fix: "Compare each `since` with a fixed length of time on its own, as in `away >= 3d`, and join the answers with `and` or `or`.",
    wrong: wrong(main!("\
resource opened: moment  needs device
resource paid: moment  needs device

component App
  derive slow = since(opened) > since(paid)
"), "since(opened) > since(paid)", 0, Stage::Writing),
    right: main!("\
resource opened: moment  needs device
resource paid: moment  needs device

component App
  derive slow = since(opened) > 3d and since(paid) < 1d
"),
};
