#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 313;
pub(crate) const WRITTEN: &[&str] = &["StackNotListed"];

pub const STACK_NOT_LISTED: Kind = Kind {
    id: "stack.not_listed",
    unit: Unit::Place,
    rule: "A route shows nothing until the root's view lists the stack and says which component each route shows.",
    fix: "Write, as the root's view, `for e in stack(nav) key=e.id` with the component for each route beneath it.",
    wrong: wrong(main!(concat!(router_top!(), router_open!(), router_close!(), router_paywall!())), "App", 0, Stage::Checking),
    right: main!(router_base!()),
};
