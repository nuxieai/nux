#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 144;

/// PROPOSED: a text's look on an element that shows no text.
pub const STYLE_TEXT_ONLY: Kind = Kind {
    id: "style.text_only",
    unit: Unit::Place,
    rule: "`font`, `font-family`, `font-size`, `font-weight`, `font-style`, `line-height`, `letter-spacing`, `text-align`, `text-decoration`, `text-overflow`, `white-space` and `text-transform` are a text's look: they go on a `text`, or in a style it takes, and an element that shows no text has none.",
    fix: "Put it on the `text` that shows the words, or in a style that `text` takes.",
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
    column font-size=14
      button press=close
        text \"Close\"
"), "font-size=14", 0, Stage::Writing),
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
      button press=close
        text \"Close\" font-size=14
"),
};
