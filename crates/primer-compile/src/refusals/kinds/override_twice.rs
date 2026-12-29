#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 529;

pub const OVERRIDE_TWICE: Kind = Kind {
    id: "override.twice",
    unit: Unit::Place,
    rule: "A component use may override each target path at most once (and root overrides cannot appear both inline on the use line and in an `override \"root\"` block).",
    fix: "Merge both overrides for the same target into a single `override` block.",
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
        background-color=#16A34A
      override \"badge\"
        opacity=0.8
"), "override \"badge\"", 1, Stage::Checking),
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
        opacity=0.8
"),
};
