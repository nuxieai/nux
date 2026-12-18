#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 330;

pub const LOCATION_VALUE: Kind = Kind {
    id: "location.value",
    unit: Unit::Place,
    rule: "A location is made by `path`, handed to `push`, `replace`, `go` or `open`, received by an action or passed as a prop. It is not compared, joined into text, saved or sent.",
    fix: "Read it from the entry it makes: `nav = go(nav, to)`, then `match top(nav) { case some(entry) => entry.name, case none => \"\" }` or `e.params.<name>`.",
    wrong: wrong(
        main!(navigate_root!("", "  state label = \"\"\n  on navigate\n    follow\n  action follow(to: Location)\n    nav = go(nav, to)\n    label = `At ${to}`\n")),
        "to",
        2,
        Stage::Checking,
    ),
    right: main!(navigate_root!("", "  state label = \"\"\n  on navigate\n    follow\n  action follow(to: Location)\n    nav = go(nav, to)\n    label = match top(nav) { case some(entry) => entry.name, case none => \"\" }\n")),
};
