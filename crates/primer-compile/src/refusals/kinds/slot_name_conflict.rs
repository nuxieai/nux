#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 517;

pub const SLOT_NAME_CONFLICT: Kind = Kind {
    id: "slot.name_conflict",
    unit: Unit::Place,
    rule: "A named `slot` cannot share a name with a `prop`, `state`, `derive`, or `action` of the same component.",
    fix: "Rename the slot or the colliding member so every name on the component is distinct.",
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
  props
    badge: string
  slot badge
  view
    row
      text badge
      children badge

component Home
  view
    Card(badge=\"New\")
"), "badge", 1, Stage::Checking),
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
  props
    label: string
  slot badge
  view
    row
      text label
      children badge

component Home
  view
    Card(label=\"New\")
"),
};
