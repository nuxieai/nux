#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 324;
pub(crate) const WRITTEN: &[&str] = &["StackEmptyAsked"];

/// `empty(nav)` written where a yes or no is asked: an `if`, a task's
/// `when`, `not`, a side of `and` or `or`.
pub const STACK_EMPTY_ASKED: Kind = Kind {
    id: "stack.empty_asked",
    unit: Unit::Place,
    rule: "`empty(nav)` empties the stack: it gives the router with nothing showing, and answers no question.",
    fix: "Ask whether nothing is showing with `depth(nav) == 0`.",
    wrong: wrong(
        main!(concat!(router_top!(), router_open!(), router_close!(), "  action finish\n    if empty(nav)\n      exit\n", router_view!(), router_paywall!())),
        "empty(nav)",
        0,
        Stage::Checking,
    ),
    right: main!(concat!(router_top!(), router_open!(), router_close!(), "  action finish\n    if depth(nav) == 0\n      exit\n", router_view!(), router_paywall!())),
};
