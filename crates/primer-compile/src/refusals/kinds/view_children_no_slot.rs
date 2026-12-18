#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 449;

pub const VIEW_CHILDREN_NO_SLOT: Kind = Kind {
    id: "view.children_no_slot",
    unit: Unit::Place,
    rule: "`children` places the elements passed beneath a use of a component, so the component must declare `slot`.",
    fix: "Add `slot` to the component, or remove `children` from its view.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Card
  view
    column
      children

component Home
  props
    close: action
  view
    column
      Card
"), "children", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Card
  slot
  view
    column
      children

component Home
  props
    close: action
  view
    column
      Card
"),
};
