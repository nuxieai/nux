#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 75;

/// PROPOSED: a `resource` a host hands in with no side written.
pub const RESOURCE_PLACE: Kind = Kind {
    id: "resource.place",
    unit: Unit::Place,
    rule: "A `resource` a host hands in says once which side hands it in, straight after the word `resource`: `resource client` or `resource server`.",
    fix: "Write `client` or `server` after `resource`.",
    wrong: wrong(main!("\
resource level: number

component App
"), "level", 0, Stage::Checking),
    right: main!("\
resource client level: number

component App
"),
};
