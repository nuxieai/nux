#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 310;
pub(crate) const WRITTEN: &[&str] = &["StackPlaceBehind", "StackPlaceComponent"];

pub const STACK_PLACE: Kind = Kind {
    id: "stack.place",
    unit: Unit::Place,
    rule: "The root's view begins with the `for` over the stack, with nothing around it: a host finds each row there to show it.",
    fix: "Write the `for` straight under `view`, and move the `column`'s layout into the component each row shows.",
    wrong: wrong(
        main!(concat!(router_top!(), router_open!(), router_close!(), "  view\n    column\n      for e in stack(nav) key=e.id\n        Paywall(close=close)\n", router_paywall!())),
        "for",
        0,
        Stage::Checking,
    ),
    right: main!(router_base!()),
};
