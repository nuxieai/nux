#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 452;
pub(crate) const WRITTEN: &[&str] = &["ControlAppearanceUnquoted", "ControlAppearanceNone", "ControlAppearanceAuto"];

/// A control's `appearance=` is not `"platform"` or `"custom"` written out in
/// quotes (unquoted, `"none"`, `"auto"`, another value, or worked out).
pub const CONTROL_APPEARANCE: Kind = Kind {
    id: "control.appearance",
    unit: Unit::Place,
    rule: "A control's `appearance` is fixed when the plan is made: `\"platform\"` or `\"custom\"`, written out in quotes.",
    fix: "Write `appearance=\"platform\"` for the platform's own control or `appearance=\"custom\"` for our engine's.",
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
      toggle id=\"alerts\" checked=alerts change=set_alerts label=\"Alerts\" appearance=platform
"), "platform", 0, Stage::Checking),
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
      toggle id=\"alerts\" checked=alerts change=set_alerts label=\"Alerts\" appearance=\"platform\"
"),
};
