#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 453;

/// A `toggle`, `slider`, or `select` has no `label=` (or a blank one).
pub const CONTROL_NO_LABEL: Kind = Kind {
    id: "control.no_label",
    unit: Unit::Place,
    rule: "Every `toggle`, `slider` and `select` has a `label=` so a screen reader can name it.",
    fix: "Give it a `label=`, such as `label=\"Notifications\"`.",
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
  state alerts = true
  action set_alerts(on: boolean)
    alerts = on
  view
    column
      toggle id=\"alerts\" checked=alerts change=set_alerts
"), "toggle", 0, Stage::Checking),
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
  state alerts = true
  action set_alerts(on: boolean)
    alerts = on
  view
    column
      toggle id=\"alerts\" checked=alerts change=set_alerts label=\"Alerts\"
"),
};
