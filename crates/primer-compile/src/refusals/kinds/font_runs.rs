#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 54;
pub(crate) const WRITTEN: &[&str] = &["FontRunsRun"];

/// A text's font worked out as the view runs: a `font-family` that is
/// not a name written out, or that a choice of styles or a `:disabled`
/// part gives as two names. Refused at the attribute, or at the tag when
/// a style gives it. A weight and a slant may be worked out as the view
/// runs: the text switches to the nearest face.
pub const FONT_RUNS: Kind = Kind {
    id: "font.runs",
    unit: Unit::Place,
    rule: "A text's font is a name written out: `font-family` is not worked out as the view runs.",
    fix: "Write the text once under each side of an `if`, each with its own `font-family`.",
    wrong: wrong_with(main!("\
routes nav
  home \"/\"

event client started()

font \"Brand\" = \"assets/brand.ttf\"
font \"Display\" = \"assets/brand-bold.ttf\"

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
  state bold = false
  view
    column
      text \"Annual\" font-family=(bold ? \"Display\" : \"Brand\")
      button press=close
        text \"Close\"
"), FONTS, "font-family=(bold ? \"Display\" : \"Brand\")", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

font \"Brand\" = \"assets/brand.ttf\"
font \"Display\" = \"assets/brand-bold.ttf\"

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
  state bold = false
  view
    column
      if bold
        text \"Annual\" font-family=\"Display\"
      else
        text \"Annual\" font-family=\"Brand\"
      button press=close
        text \"Close\"
"),
};
