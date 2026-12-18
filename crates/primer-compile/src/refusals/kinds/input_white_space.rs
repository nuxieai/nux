#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 304;

/// `white-space` on an `input`: a text field is always one line that
/// scrolls sideways and never wraps.
pub const INPUT_WHITE_SPACE: Kind = Kind {
    id: "input.white_space",
    unit: Unit::Place,
    rule: "An `input` is always one line that scrolls sideways and never wraps; `white-space` belongs on a `text`.",
    fix: "Remove `white-space` from the `input` or its style, and put it on a `text` instead.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state name = \"\"
  action keep(text: string)
    name = text
  view
    column padding=24
      input id=\"name\" value=name change=keep label=\"Name\" height=44 white-space=\"nowrap\"
"), "white-space=\"nowrap\"", 0, Stage::Writing),
    right: main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state name = \"\"
  action keep(text: string)
    name = text
  view
    column padding=24
      input id=\"name\" value=name change=keep label=\"Name\" height=44
"),
};
