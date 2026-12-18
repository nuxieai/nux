#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 303;

/// `text-overflow` on an `input`: a text field scrolls its own line sideways
/// and draws no ellipsis.
pub const INPUT_TEXT_OVERFLOW: Kind = Kind {
    id: "input.text_overflow",
    unit: Unit::Place,
    rule: "An `input` scrolls its own line sideways as you type and draws no ellipsis; `text-overflow` belongs on a `text`.",
    fix: "Remove `text-overflow` from the `input` or its style, and put it on a `text` instead.",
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
      input id=\"name\" value=name change=keep label=\"Name\" height=44 text-overflow=\"ellipsis\"
"), "text-overflow=\"ellipsis\"", 0, Stage::Writing),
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
