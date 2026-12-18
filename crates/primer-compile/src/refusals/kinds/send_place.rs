#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 63;

/// PROPOSED: a `send` with no place written, or two.
pub const SEND_PLACE: Kind = Kind {
    id: "send.place",
    unit: Unit::Place,
    rule: "A `send` says once where it runs, straight after the word `send`: `send client` or `send server`.",
    fix: "Write `client` or `server` after `send`.",
    wrong: wrong(main!("\
send ping()

component App
"), "ping", 0, Stage::Checking),
    right: main!("\
send client ping()

component App
"),
};
