#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 526;

pub const OVERRIDE_TARGET_MISSING: Kind = Kind {
    id: "override.target_missing",
    unit: Unit::Place,
    rule: "An `override \"<path>\"` must match an element `id` (or nested `use` `id` path, or `\"root\"` on a single-root component) inside the component being used.",
    fix: "Spell an `id` that exists inside the component, or add `id=\"…\"` to the target element in the component.",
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
    box id=\"title\"
      text \"Pro\"

component Home
  view
    Card
      override \"badge\"
        background-color=#16A34A
"), "\"badge\"", 0, Stage::Checking),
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
    box id=\"title\"
      text \"Pro\"

component Home
  view
    Card
      override \"title\"
        background-color=#16A34A
"),
};
