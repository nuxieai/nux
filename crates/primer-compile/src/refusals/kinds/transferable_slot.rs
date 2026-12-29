#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 525;

pub const TRANSFERABLE_SLOT: Kind = Kind {
    id: "transferable.slot",
    unit: Unit::Place,
    rule: "A `transferable` component stays one live instance across pages, so it can't specialize per call site for named slots, `children` fallbacks, `has_slot`, or instance overrides.",
    fix: "Remove `transferable` from the component, or pass differences via props and use only the unnamed `slot` with bare `children`.",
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

component Card transferable
  slot badge
  view
    column
      children badge

component Home
  view
    Card
      slot badge
        text \"Pro\"
"), "slot badge", 0, Stage::Checking),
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
  slot badge
  view
    column
      children badge

component Home
  view
    Card
      slot badge
        text \"Pro\"
"),
};
