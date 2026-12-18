#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 140;

/// PROPOSED: a name in `class=` or `from` that no style has.
pub const STYLE_UNKNOWN: Kind = Kind {
    id: "style.unknown",
    unit: Unit::Place,
    rule: "`class=` and `from` name a `style`, declared at the top of a file and brought into another with `use`.",
    fix: "Name a style in reach, or declare it at the top of the file: `style Name` with its attributes beneath it.",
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
    column class=Crad
      button press=close
        text \"Close\"
"), "Crad", 0, Stage::Checking),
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
