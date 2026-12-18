#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 314;
pub(crate) const WRITTEN: &[&str] = &["RouteNoRowCase", "RouteNoRowBare"];

pub const ROUTE_NO_ROW: Kind = Kind {
    id: "route.no_row",
    unit: Unit::Place,
    rule: "Every route of `routes` has a row in the stack's `for`: a push of one without a row would show nothing.",
    fix: "Add `if e.name == \"detail\"` beneath the `for`, with the component it shows beneath it; or remove `detail` from `routes`.",
    wrong: wrong(
        main!(concat!(
            "routes nav\n  paywall \"/paywall\"\n  detail \"/detail\"\n\nevent client started()\n\ncomponent App\n  on started\n    open\n",
            router_open!(),
            router_close!(),
            "  view\n    for e in stack(nav) key=e.id\n      if e.name == \"paywall\"\n        Paywall(close=close)\n",
            router_paywall!()
        )),
        "for",
        0,
        Stage::Checking,
    ),
    right: main!(concat!(
        "routes nav\n  paywall \"/paywall\"\n  detail \"/detail\"\n\nevent client started()\n\ncomponent App\n  on started\n    open\n",
        router_open!(),
        router_close!(),
        "  view\n    for e in stack(nav) key=e.id\n      if e.name == \"paywall\"\n        Paywall(close=close)\n      if e.name == \"detail\"\n        Paywall(close=close)\n",
        router_paywall!()
    )),
};
