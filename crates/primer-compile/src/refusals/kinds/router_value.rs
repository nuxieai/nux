#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 323;
pub(crate) const WRITTEN: &[&str] = &["RouterValueAssigned", "RouterValueHeld", "RouterValueHost"];

pub const ROUTER_VALUE: Kind = Kind {
    id: "router.value",
    unit: Unit::Place,
    rule: "A router is read by `top`, `stack` and `depth`, changed by `push`, `back`, `replace`, `go`, `open` and `empty`, and handed on as a `Router`. It is not compared, saved or sent: the root's router is the one that shows.",
    fix: "Compare what it shows: `match top(nav) { case some(entry) => entry.name == \"paywall\", case none => false }`, `depth(nav) > 1`.",
    wrong: wrong(
        main!(concat!(
            router_top!(),
            router_open!(),
            router_close!(),
            "  action settle(saved: Router)\n    if nav == saved\n      exit\n",
            router_view!(),
            router_paywall!()
        )),
        "nav == saved",
        0,
        Stage::Checking,
    ),
    right: main!(concat!(
        router_top!(),
        router_open!(),
        router_close!(),
        "  action settle(saved: Router)\n    match top(nav)\n      case some(entry)\n        if entry.name == \"paywall\"\n          exit\n      case none\n",
        router_view!(),
        router_paywall!()
    )),
};
