#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 306;
pub(crate) const WRITTEN: &[&str] = &["RouterLocationText", "RouterLocationName", "RouterLocationOther"];

pub const ROUTER_LOCATION: Kind = Kind {
    id: "router.location",
    unit: Unit::Place,
    rule: "A place to go is written `path(\"<route>\", <values>)`, which is checked against the `routes` table: the route exists, and it is given each parameter its path names.",
    fix: "Write `path(\"paywall\")`.",
    wrong: wrong(
        main!(concat!(router_top!(), "  action open\n    nav = push(nav, \"/paywall\")\n", router_close!(), router_view!(), router_paywall!())),
        "\"/paywall\"",
        1,
        Stage::Checking,
    ),
    right: main!(router_base!()),
};
