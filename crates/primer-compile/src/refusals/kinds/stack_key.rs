#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 309;
pub(crate) const WRITTEN: &[&str] = &["StackKey"];

pub const STACK_KEY: Kind = Kind {
    id: "stack.key",
    unit: Unit::Place,
    rule: "A row of the stack is kept by its entry's `id`, which no other entry ever has.",
    fix: "Write `key=e.id`.",
    wrong: wrong(
        main!(concat!(router_top!(), router_open!(), router_close!(), "  view\n    for e in stack(nav) key=e.name\n      Paywall(close=close)\n", router_paywall!())),
        "e.name",
        0,
        Stage::Checking,
    ),
    right: main!(router_base!()),
};
