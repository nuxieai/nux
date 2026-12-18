#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 311;
pub(crate) const WRITTEN: &[&str] = &["StackRowElement", "StackRowTwo", "StackElse"];

pub const STACK_ROW: Kind = Kind {
    id: "stack.row",
    unit: Unit::Place,
    rule: "A row of the stack is one component: it is what a host pushes, or presents as a sheet or a cover.",
    fix: "Write a component for it, `component Paywall` with this view, and use it as the row: `Paywall()`.",
    wrong: wrong(main!(router_row!("text \"Paywall\"")), "text", 0, Stage::Checking),
    right: main!(router_base!()),
};
