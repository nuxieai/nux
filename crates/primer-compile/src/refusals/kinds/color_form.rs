#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 202;
pub(crate) const READER: bool = true;

/// PROPOSED: a color written another way than `#` and 3, 4, 6 or 8 hex
/// digits.
pub const COLOR_FORM: Kind = Kind {
    id: "color.form",
    unit: Unit::Place,
    rule: "A color is `#` and 3, 4, 6 or 8 hex digits: `#1d1d1f`.",
    fix: "Write it as `#` and 3, 4, 6 or 8 hex digits.",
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

component Home
  props
    close: action
  view
    column
      text \"Hi\" color=#1d1d1
"), "#1d1d1", 0, Stage::Checking),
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

component Home
  props
    close: action
  view
    column
      text \"Hi\" color=#1d1d1f
"),
};
