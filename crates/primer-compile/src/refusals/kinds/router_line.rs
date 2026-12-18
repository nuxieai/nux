#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 305;
pub(crate) const WRITTEN: &[&str] = &["RouterLine", "RouterLineBuilt", "RouterLineComponent"];

pub const ROUTER_LINE: Kind = Kind {
    id: "router.line",
    unit: Unit::Place,
    rule: "`push` gives a router and changes nothing by itself.",
    fix: "Store what it gives: `nav = push(nav, path(\"paywall\"))`.",
    wrong: wrong(
        main!(concat!(router_top!(), "  action open\n    push(nav, path(\"paywall\"))\n", router_close!(), router_view!(), router_paywall!())),
        "push(nav, path(\"paywall\"))",
        0,
        Stage::Checking,
    ),
    right: main!(router_base!()),
};
