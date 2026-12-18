#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 125;

/// A `::placeholder` that colors no words: on an `input` with no `placeholder=`, or in a style that elements take but no `input` with a `placeholder=` does.
pub const PLACEHOLDER_UNUSED: Kind = Kind {
    id: "placeholder.unused",
    unit: Unit::Place,
    rule: "A `::placeholder` colors an `input`'s `placeholder=` words; one that no `input` with a `placeholder=` takes colors nothing.",
    fix: "Give the `input` a `placeholder=`, or take the `::placeholder` out.",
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
      input id=\"name\" value=name change=rename label=\"Name\"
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
"),
};
