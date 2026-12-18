#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 302;

/// `text-decoration` on an `input`: a text field draws its text natively with
/// no underline or line-through, and the runtime's `TextInput` ignores
/// `TextStyleDecoration`.
pub const INPUT_DECORATION: Kind = Kind {
    id: "input.decoration",
    unit: Unit::Place,
    rule: "An `input` draws its text natively with no underline or line-through; `text-decoration` belongs on a `text`.",
    fix: "Remove `text-decoration` from the `input` or its style, and put it on a `text` instead.",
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
      input id=\"name\" value=name change=keep label=\"Name\" height=44 text-decoration=\"underline\"
"), "text-decoration=\"underline\"", 0, Stage::Writing),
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
