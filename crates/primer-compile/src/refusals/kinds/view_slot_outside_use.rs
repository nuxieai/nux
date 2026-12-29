#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 521;

pub const VIEW_SLOT_OUTSIDE_USE: Kind = Kind {
    id: "view.slot_outside_use",
    unit: Unit::Place,
    rule: "A `slot <name>` block fills a named slot directly beneath a component use, never inside a built-in tag or control-flow block.",
    fix: "Move `slot <name>` directly beneath the component use that declares it, or remove `slot`.",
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
  view
    column
      slot leading
        text \"Hi\"
"), "slot", 0, Stage::Checking),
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
  view
    column
      text \"Hi\"
"),
};
