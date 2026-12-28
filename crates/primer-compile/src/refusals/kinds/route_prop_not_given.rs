#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 22;
pub(crate) const WRITTEN: &[&str] = &["RowNeedsOne", "RowNeedsMany"];

pub const ROUTE_PROP_NOT_GIVEN: Kind = Kind {
    id: "route.prop_not_given",
    unit: Unit::Place,
    rule: "A row of the stack gives every required prop of its component (those without `= default` or `option<T>`), by `name=value` or shorthand `name`.",
    fix: "Give it on the row, or declare a default on the prop.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home

component Home
  props
    close: action
"), "Home", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
"),
};
