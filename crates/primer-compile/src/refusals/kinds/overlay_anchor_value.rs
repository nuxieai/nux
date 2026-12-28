#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 508;

pub const OVERLAY_ANCHOR_VALUE: Kind = Kind {
    id: "overlay.anchor_value",
    unit: Unit::Place,
    rule: "`anchor=` takes a fixed quoted dashed identifier starting with `--`, such as `anchor=\"--info\"`, and every `overlay` requires one.",
    fix: "Write a fixed quoted name starting with `--` (letters, digits, `-`, or `_`), such as `anchor=\"--info\"`.",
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
      button anchor=\"info\"
        text \"Info\"
"),
        "\"info\"",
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
"),
};
