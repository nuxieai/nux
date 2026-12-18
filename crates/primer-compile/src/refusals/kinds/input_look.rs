#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 301;

/// PROPOSED: no document has an id for a property of a flex box's layout
/// on an `input`. An `input` centers its line in its content box itself,
/// as a browser's `<input>` does, so it would compile and do nothing.
/// Raised beside the centering (UNIV-7491).
pub const INPUT_LOOK: Kind = Kind {
    id: "input.look",
    unit: Unit::Place,
    rule: "An `input` places its own line and shows what the person typed. `gap`, `flex-direction`, `flex-wrap`, `justify-content`, `align-items` and `align-content` belong to a `column` or a `row`; `text-transform` belongs to a `text`.",
    fix: "Remove the property from the `input`. To place the `input`, write it on the `column` or `row` around it; align its text with `text-align` or `padding`, and use `text-transform` on a `text`.",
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
      input id=\"name\" value=name change=keep label=\"Name\" height=44 justify-content=\"center\"
"), "justify-content=\"center\"", 0, Stage::Writing),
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
