#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 23;

pub const FLOW_OUTSIDE_ROOT: Kind = Kind {
    id: "flow.outside_root",
    unit: Unit::Place,
    rule: "Only the root's actions present, leave or send: Changes to the router and `exit` are the root's. A component asks for them by calling an `action` prop the root hands in.",
    fix: "Declare an `action` prop and let the root hand the action in.",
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
      Home(close=leave)

component Home
  props
    close: action
  action quit
    exit
"), "exit", 1, Stage::Checking),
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
  action quit
    close
"),
};
