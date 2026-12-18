#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 123;

/// A property other than `color` in a `::placeholder` block: the placeholder draws in the field's font.
pub const PLACEHOLDER_PROPERTY: Kind = Kind {
    id: "placeholder.property",
    unit: Unit::Place,
    rule: "A `::placeholder` block takes only `color`; the placeholder's font, size and weight are the field's.",
    fix: "Keep `color` in the block, and write the font and size on the `input`.",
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
  action rename(text: string)
    name = text
  view
    column
      input id=\"name\" value=name change=rename label=\"Name\" placeholder=\"Your name\"
        ::placeholder
          font-size=14
"), "font-size", 0, Stage::Checking),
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
  action rename(text: string)
    name = text
  view
    column
      input id=\"name\" value=name change=rename label=\"Name\" placeholder=\"Your name\"
        ::placeholder
          color=#8e8e93
"),
};
