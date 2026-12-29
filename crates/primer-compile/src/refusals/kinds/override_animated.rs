#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 531;

pub const OVERRIDE_ANIMATED: Kind = Kind {
    id: "override.animated",
    unit: Unit::Place,
    rule: "An instance override cannot overwrite a property already driven by a `keyframes` timeline or `animator` on the target element inside the component.",
    fix: "Remove the conflicting property from the `override`, or drive it through a component prop instead.",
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

keyframes pulse
  from
    opacity=0.4
  to
    opacity=1

component Card
  view
    box id=\"badge\" animation=\"pulse 1s infinite\"
      text \"Pro\"

component Home
  view
    Card
      override \"badge\"
        opacity=0.5
"), "opacity=0.5", 0, Stage::Checking),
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

keyframes pulse
  from
    opacity=0.4
  to
    opacity=1

component Card
  view
    box id=\"badge\" animation=\"pulse 1s infinite\"
      text \"Pro\"

component Home
  view
    Card
      override \"badge\"
        background-color=#16A34A
"),
};
