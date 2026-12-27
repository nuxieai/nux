#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 63;

/// PROPOSED: a `send` with no `needs` clause (or place) written, or two places.
pub const SEND_PLACE: Kind = Kind {
    id: "send.place",
    unit: Unit::Place,
    rule: "A `send` or `source` declares `needs` capabilities (`needs device`, `needs cloud`), or uses `send server` / `source server` for server-side steps.",
    fix: "Add a `needs` clause (for example `needs device` or `needs cloud`) for a host extern, or use `send server` / `source server` when declaring indented server steps.",
    wrong: wrong(main!("\
send ping()

component App
"), "ping", 0, Stage::Checking),
    right: main!("\
send ping()  needs device

component App
"),
};
