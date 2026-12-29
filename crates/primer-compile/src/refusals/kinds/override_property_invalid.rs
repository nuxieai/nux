#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 530;

pub const OVERRIDE_PROPERTY_INVALID: Kind = Kind {
    id: "override.property_invalid",
    unit: Unit::Place,
    rule: "An instance override may only set valid look properties, a non-colliding `press=` action, or matching static `text`/`image`/`symbol` content—never structural bindings (`id`, `role`, `class`, `disabled`, `value`, `checked`, `animation`, `transition`) or properties invalid on the target tag.",
    fix: "Remove the invalid override property, or expose it as a typed prop on the component.",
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

component Card
  view
    box id=\"badge\"
      text \"Pro\"

component Home
  view
    Card
      override \"badge\"
        role=\"button\"
"), "role", 0, Stage::Checking),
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

component Card
  view
    box id=\"badge\"
      text \"Pro\"

component Home
  view
    Card
      override \"badge\"
        background-color=#16A34A
"),
};
