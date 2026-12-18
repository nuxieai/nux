#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 22;
pub(crate) const WRITTEN: &[&str] = &["RowNeedsOne", "RowNeedsMany"];

pub const ROUTE_PROP_NOT_GIVEN: Kind = Kind {
    id: "route.prop_not_given",
    unit: Unit::Place,
    rule: "A row of the stack gives every prop of its component, by name, so each prop is supplied exactly once.",
    fix: "Give it on the row. A row of the stack gives every prop of its component.",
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
