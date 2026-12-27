#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 75;

/// PROPOSED: a `resource` a host hands in with no capability (`needs`) written, or legacy side-first placement.
pub const RESOURCE_PLACE: Kind = Kind {
    id: "resource.place",
    unit: Unit::Place,
    rule: "A `resource` a host hands in declares its capability with `needs` (`resource level: number  needs client` or `needs server`), except `nux/app`'s `app`.",
    fix: "Add a `needs` clause (for example `needs client` or `needs server`) instead of a side before the name.",
    wrong: wrong(main!("\
resource level: number

component App
"), "level", 0, Stage::Checking),
    right: main!("\
resource level: number  needs client

component App
"),
};
