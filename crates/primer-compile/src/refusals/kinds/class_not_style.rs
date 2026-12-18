#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 142;

/// PROPOSED: a `class=` whose value is not a style's name.
pub const CLASS_NOT_STYLE: Kind = Kind {
    id: "class.not_style",
    unit: Unit::Place,
    rule: "`class=` takes a style's name written bare, as `class=Card`, or `(on ? CardOn : Card)` to choose one of two styles as the view runs.",
    fix: "Write a style's name bare, or choose one of two with `(… ? A : B)`.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

style Card
  padding=16 background-color=#151c1f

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
    column class=12
      button press=close
        text \"Close\"
"), "12", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

style Card
  padding=16 background-color=#151c1f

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
    column class=Card
      button press=close
        text \"Close\"
"),
};
