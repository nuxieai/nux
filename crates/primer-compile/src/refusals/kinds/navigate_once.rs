#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 334;

pub const NAVIGATE_ONCE: Kind = Kind {
    id: "navigate.once",
    unit: Unit::Place,
    rule: "`on navigate` never starts an Experience, so there is nothing for `once` to count.",
    fix: "Write the action alone beneath `on navigate`.",
    wrong: wrong(main!(navigate_root!("", "  on navigate\n    once(follow)\n  action follow(to: Location)\n    nav = go(nav, to)\n")), "once", 0, Stage::Checking),
    right: main!(navigate_root!("", navigate_hears!())),
};
