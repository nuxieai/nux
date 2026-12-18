#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 203;
pub(crate) const READER: bool = true;

/// PROPOSED: a token's dark color written after the word `dark`, which is
/// not a form.
pub const COLOR_DARK_WORD: Kind = Kind {
    id: "color.dark_word",
    unit: Unit::Place,
    rule: "A color that differs between light and dark is written `light-dark(light, dark)` in quotes, in a style or as a token's value: `ink = \"light-dark(#16211d, #eef3f1)\"`.",
    fix: "Write the two colors as `\"light-dark(#432D25, #F3E9E0)\"`.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

theme
  ink = #432D25 dark #F3E9E0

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
      text \"Hi\" color=\"ink\"
"), "#432D25 dark #F3E9E0", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

theme
  ink = \"light-dark(#432D25, #F3E9E0)\"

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
      text \"Hi\" color=\"ink\"
"),
};
