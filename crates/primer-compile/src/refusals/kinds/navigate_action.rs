#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 333;

pub const NAVIGATE_ACTION: Kind = Kind {
    id: "navigate.action",
    unit: Unit::Place,
    rule: "The action under `on navigate` takes the one `Location` the address matched.",
    fix: "Write `action follow(to: Location)` with `nav = go(nav, to)`, and hear it: `on navigate` then `follow`.",
    wrong: wrong(main!(navigate_root!("", "  on navigate\n    follow\n  action follow\n    nav = push(nav, path(\"plans\"))\n")), "follow", 0, Stage::Checking),
    right: main!(navigate_root!("", navigate_hears!())),
};
