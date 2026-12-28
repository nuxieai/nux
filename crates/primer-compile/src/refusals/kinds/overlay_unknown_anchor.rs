#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 509;

pub const OVERLAY_UNKNOWN_ANCHOR: Kind = Kind {
    id: "overlay.unknown_anchor",
    unit: Unit::Place,
    rule: "An `overlay`'s `anchor=\"--name\"` must match an element declaring `anchor=\"--name\"` in the same component or `for` row.",
    fix: "Declare `anchor=\"--name\"` on an element in this component or row, or match an existing anchor name.",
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
      button
        text \"Info\"
      overlay anchor=\"--info\"
        text \"Details\"
"),
        "\"--info\"",
        0,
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
      button anchor=\"--info\"
        text \"Info\"
      overlay anchor=\"--info\"
        text \"Details\"
"),
};
