#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 156;

/// PROPOSED: what a route row hands an action ahead of the prop's own
/// values is a constant in a plan; the checker takes any value of the
/// root's.
pub const ROUTE_LEADING_NOT_FIXED: Kind = Kind {
    id: "route.leading_not_fixed",
    unit: Unit::Place,
    rule: "What a row of the stack hands an action ahead of the values its prop gives is fixed when the plan is made: a literal, an enum value, or a list or shape of them.",
    fix: "Write a fixed value there (a literal, an enum value, a list or shape of them), or have the action read the root's state itself.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

component App
  state days = 0
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave(n: number)
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave(days))

component Home
  props
    close: action
"), "days", 1, Stage::Writing),
    right: main!("\
routes nav
  home \"/\"

event client started()

component App
  state days = 0
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave(n: number)
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave(7))

component Home
  props
    close: action
"),
};
