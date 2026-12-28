#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 506;

pub const CONTROL_NOT_FOCUSABLE: Kind = Kind {
    id: "control.not_focusable",
    unit: Unit::Place,
    rule: "`focus=` and `blur=` belong on built-in focusable controls (`input`, `button`, `toggle`, `slider`, `select`), not on layout or display view tags.",
    fix: "Move `focus=` or `blur=` onto an `input`, `button`, `toggle`, `slider`, or `select` control.",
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
  state active = true
  view
    column
      box focus=active
        text \"Hello\"
"),
        "focus",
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
  state active = true
  view
    column
      button focus=active
        text \"Hello\"
"),
};
