#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 52;

/// A `font-family` that names no font declared with `font`, in any file
/// of the Experience. Refused at its value, with the edit to the one font
/// spelled near it, when there is one.
pub const FONT_UNKNOWN: Kind = Kind {
    id: "font.unknown",
    unit: Unit::Place,
    rule: "`font-family` names a font declared with `font`. A text with no `font-family` draws in the phone's own font.",
    fix: "Declare it, such as `font \"Brand\" = \"assets/brand.ttf\"`, or write the name of one that is declared.",
    wrong: wrong_with(main!("\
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
      button press=close
        text \"Close\" font-family=\"Brand\"
"), FONTS, "\"Brand\"", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

font \"Brand\" = \"assets/brand.ttf\"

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
        text \"Close\" font-family=\"Brand\"
"),
};
