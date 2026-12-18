#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 327;
pub(crate) const WRITTEN: &[&str] = &["RoutesPlaceComponent", "RoutesPlaceFile", "RoutesPlaceSecond"];

pub const ROUTES_PLACE: Kind = Kind {
    id: "routes.place",
    unit: Unit::Place,
    rule: "An Experience has one `routes` table, at the top of the root's file, before `component`.",
    fix: "Move `routes nav` and its rows to the top of the file, at the left edge, above `component App`.",
    wrong: wrong(
        main!(concat!(
            "event client started()\n\ncomponent App\n  routes nav\n    paywall \"/paywall\"\n  on started\n    open\n",
            router_open!(),
            router_close!(),
            router_view!(),
            router_paywall!()
        )),
        "routes nav",
        0,
        Stage::Checking,
    ),
    right: main!(router_base!()),
};
