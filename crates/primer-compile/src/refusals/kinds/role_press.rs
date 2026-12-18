#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 148;

/// PROPOSED: `role="button"` on a container that takes no press (UNIV-6852).
pub const ROLE_PRESS: Kind = Kind {
    id: "role.press",
    unit: Unit::Place,
    rule: "A container with `role=\"button\"` is read as a button, so it runs an action when it is pressed: it has `press=`. A container that takes no press is not a button.",
    fix: "Give the container the action it runs with `press=`, or leave `role=\"button\"` out.",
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
  view
    column
      box role=\"button\" label=\"Close\" padding=12
        text \"Close\"
"), "\"button\"", 0, Stage::Checking),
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
  view
    column
      box role=\"button\" label=\"Close\" padding=12 press=close
        text \"Close\"
"),
};
