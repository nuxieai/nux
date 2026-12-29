#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 528;

pub const OVERRIDE_OUTSIDE_USE: Kind = Kind {
    id: "override.outside_use",
    unit: Unit::Place,
    rule: "An `override \"<path>\"` block belongs directly beneath a component use, never inside a built-in tag, control-flow block, or router stack row.",
    fix: "Move `override \"<path>\"` directly beneath the component use, or remove `override`.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column
      override \"title\"
        color=#16A34A
"), "override", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column
      text \"Hi\" color=#16A34A
"),
};
