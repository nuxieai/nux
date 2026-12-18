#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 136;
pub(crate) const WRITTEN: &[&str] = &["LineClampStyle"];

pub const STYLE_UNKNOWN_PROPERTY: Kind = Kind {
    id: "style.unknown_property",
    unit: Unit::Place,
    rule: "A `style` holds a view's look in style properties spelled as in CSS, such as `padding` and `background-color`; an attribute of a tag, such as `label` or `press`, goes on the tag.",
    fix: "Use the style property meant, spelled as in CSS. An attribute of a tag goes on the tag.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

style Card
  padding=16 colour=#151c1f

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

component Home
  props
    close: action
  view
    column
      button press=close
        text \"Close\" class=Card
"), "colour", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

style Card
  padding=16 color=#151c1f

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

component Home
  props
    close: action
  view
    column
      button press=close
        text \"Close\" class=Card
"),
};
