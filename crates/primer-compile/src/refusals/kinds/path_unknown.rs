#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 307;
pub(crate) const WRITTEN: &[&str] = &["PathUnknown", "PathUnknownNoTable"];

pub const PATH_UNKNOWN: Kind = Kind {
    id: "path.unknown",
    unit: Unit::Place,
    rule: "`path` names a route of the `routes` table.",
    fix: "Write one of: `paywall`, `done`; or add a row for it to `routes`.",
    wrong: wrong(
        main!(concat!(router_top!(), "  action open\n    nav = push(nav, path(\"paywal\"))\n", router_close!(), router_view!(), router_paywall!())),
        "\"paywal\"",
        0,
        Stage::Checking,
    ),
    right: main!(router_base!()),
};
