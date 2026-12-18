#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 124;

/// A `::placeholder` block under an element that is not an `input`, which has no placeholder.
pub const PLACEHOLDER_ELEMENT: Kind = Kind {
    id: "placeholder.element",
    unit: Unit::Place,
    rule: "Only an `input` has a placeholder, so only an `input` takes a `::placeholder` block.",
    fix: "Move the block under the `input` whose placeholder it colors.",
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
      text \"Hello\"
        ::placeholder
          color=#8e8e93
"), "::placeholder", 0, Stage::Checking),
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
      text \"Hello\"
"),
};
