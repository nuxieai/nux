#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 53;

/// A font declared again with other files, refused at its name with the
/// first declaration as another place; or a weight two upright files, or
/// two italic files, of one declaration give, refused at the later file's
/// line.
pub const FONT_TWICE: Kind = Kind {
    id: "font.twice",
    unit: Unit::Place,
    rule: "A font has one set of files in an Experience, and each weight of it one upright file and one italic file.",
    fix: "Keep one declaration of the font, with one line for each weight.",
    wrong: wrong_with(main!("\
routes nav
  home \"/\"

event client started()

font \"Brand\" = \"assets/brand.ttf\"
font \"Brand\" = \"assets/brand-bold.ttf\"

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
"), FONTS, "\"Brand\"", 1, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

font \"Brand\"
  400 = \"assets/brand.ttf\"
  700 = \"assets/brand-bold.ttf\"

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
