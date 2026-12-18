#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 325;

pub const ENTRY_COMPARED: Kind = Kind {
    id: "entry.compared",
    unit: Unit::Place,
    rule: "An entry is not compared with another: compare what identifies it.",
    fix: "Compare ids or names: `e.id == other.id`.",
    wrong: wrong(
        main!(concat!(router_top!(), "  derive again = top(nav) == top(nav)\n", router_open!(), router_close!(), router_view!(), router_paywall!())),
        "top(nav) == top(nav)",
        0,
        Stage::Checking,
    ),
    right: main!(concat!(
        router_top!(),
        "  state kept: option<Entry> = none\n",
        "  derive again = match top(nav) { case some(shown) => (match kept { case some(earlier) => shown.id == earlier.id, case none => false }), case none => false }\n",
        "  action open\n    kept = top(nav)\n    nav = push(nav, path(\"paywall\"))\n",
        router_close!(),
        router_view!(),
        router_paywall!()
    )),
};
