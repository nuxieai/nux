#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 519;

pub const SLOT_TWICE: Kind = Kind {
    id: "slot.twice",
    unit: Unit::Place,
    rule: "Each slot on a component is declared once: at most one unnamed `slot`, and each named `slot <name>` once.",
    fix: "Remove the duplicate `slot` line, or give the second slot a different name.",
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
  slot leading
  slot leading
  view
    row
      children leading

component Home
  view
    Card
"), "slot leading", 1, Stage::Checking),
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
  slot leading
  slot trailing
  view
    row
      children leading
      children trailing

component Home
  view
    Card
"),
};
