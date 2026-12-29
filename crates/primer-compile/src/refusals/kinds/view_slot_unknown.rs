#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 519;

pub const VIEW_SLOT_UNKNOWN: Kind = Kind {
    id: "view.slot_unknown",
    unit: Unit::Place,
    rule: "A `slot <name>` block or `has_slot(<name>)` call must name a slot declared by that component.",
    fix: "Declare `slot <name>` on the component, or spell an existing slot name.",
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
  view
    row
      children leading

component Home
  view
    Card
      slot badge
        text \"New\"
"), "badge", 0, Stage::Checking),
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
  view
    row
      children leading

component Home
  view
    Card
      slot leading
        text \"New\"
"),
};
