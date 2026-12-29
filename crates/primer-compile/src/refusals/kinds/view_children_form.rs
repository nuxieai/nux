#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 450;

pub const VIEW_CHILDREN_FORM: Kind = Kind {
    id: "view.children_form",
    unit: Unit::Place,
    rule: "`children` (or `children <name>`) takes no attributes or call arguments; optional indented lines beneath it provide default fallback content.",
    fix: "Write `children` alone on its line; wrap it in a `column` or `row` to style or lay out what is passed.",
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
  slot
  view
    column
      children padding=8

component Home
  props
    close: action
  view
    column
      Card
"), "children padding=8", 0, Stage::Checking),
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
    column padding=8
      children

component Home
  props
    close: action
  view
    column
      Card
"),
};
