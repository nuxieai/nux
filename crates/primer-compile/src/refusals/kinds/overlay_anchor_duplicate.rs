#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 507;

pub const OVERLAY_ANCHOR_DUPLICATE: Kind = Kind {
    id: "overlay.anchor_duplicate",
    unit: Unit::Place,
    rule: "Each `anchor=\"--name\"` declared in a component or `for` row must have a unique dashed name.",
    fix: "Give each anchored element in this component or row its own distinct `anchor=\"--name\"`.",
    wrong: wrong(
        main!("\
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
      button anchor=\"--tip\"
        text \"One\"
      button anchor=\"--tip\"
        text \"Two\"
"),
        "\"--tip\"",
        1,
        Stage::Checking,
    ),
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
      button anchor=\"--tip-one\"
        text \"One\"
      button anchor=\"--tip-two\"
        text \"Two\"
"),
};
