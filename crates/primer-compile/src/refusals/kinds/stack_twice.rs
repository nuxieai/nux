#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 312;
pub(crate) const WRITTEN: &[&str] = &["StackTwice"];

pub const STACK_TWICE: Kind = Kind {
    id: "stack.twice",
    unit: Unit::Place,
    rule: "The stack is listed once: each entry is one component on screen.",
    fix: "Remove this `for`, and give the first one an `if e.name == \"paywall\"` line for each route, naming that route.",
    wrong: wrong(
        main!(concat!(
            router_top!(),
            router_open!(),
            router_close!(),
            "  view\n    for e in stack(nav) key=e.id\n      Paywall(close=close)\n    for f in stack(nav) key=f.id\n      Paywall(close=close)\n",
            router_paywall!()
        )),
        "for",
        1,
        Stage::Checking,
    ),
    right: main!(router_base!()),
};
