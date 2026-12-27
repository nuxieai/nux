#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 63;

/// PROPOSED: a `send` or `source` with no `needs` clause written, or legacy side-first placement.
pub const SEND_PLACE: Kind = Kind {
    id: "send.place",
    unit: Unit::Place,
    rule: "A `send` or `source` declares its required capabilities with `needs` (for example `needs client` or `needs server`), never a side before its name.",
    fix: "Add a `needs` clause (for example `needs client` or `needs server`) instead of a side before the name.",
    wrong: wrong(main!("\
send ping()

component App
"), "ping", 0, Stage::Checking),
    right: main!("\
send ping()  needs client

component App
"),
};
