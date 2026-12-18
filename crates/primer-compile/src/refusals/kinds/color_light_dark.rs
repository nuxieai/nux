#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 204;

/// PROPOSED: `light-dark()` written with other than two colors, or where
/// no color goes.
pub const COLOR_LIGHT_DARK: Kind = Kind {
    id: "color.light_dark",
    unit: Unit::Place,
    rule: "`light-dark(light, dark)` is a color of the look: two colors, the light one first, each a token of the theme, `#` and hex digits, or another `light-dark()`. It is written in quotes where a color goes, in a style, on a tag or as a token's value.",
    fix: "Write two colors, the light one first: `\"light-dark(#f6f8f7, #0d1214)\"`.",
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
      text \"Hi\" color=\"light-dark(#16211d)\"
"), "light-dark(#16211d)", 0, Stage::Checking),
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
      text \"Hi\" color=\"light-dark(#16211d, #eef3f1)\"
"),
};
