#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 75;

/// PROPOSED: a `resource` a host hands in with no capability (`needs`) or side written.
pub const RESOURCE_PLACE: Kind = Kind {
    id: "resource.place",
    unit: Unit::Place,
    rule: "A `resource` a host hands in declares what capability provides it (`resource level: number  needs device` or `needs cloud`), unless it is `nux/app`'s built-in `app` resource.",
    fix: "Add a `needs` clause (for example `needs device` or `needs cloud`).",
    wrong: wrong(main!("\
resource level: number

component App
"), "level", 0, Stage::Checking),
    right: main!("\
resource level: number  needs device

component App
"),
};
