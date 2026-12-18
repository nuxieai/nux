#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 122;

/// An element drawn over a platform control: a platform control is drawn over everything on its component.
pub const ISLAND_COVERED: Kind = Kind {
    id: "island.covered",
    unit: Unit::Place,
    rule: "A platform control (`input` by default, or `button`, `toggle`, `slider` or `select` with `appearance=\"platform\"`) is drawn over everything else on its component. Nothing is drawn over it.",
    fix: "In a `stack`, write the platform control last.",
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
  state sent = false
  action rename(text: string)
    name = text
  action send
    sent = true
  view
    column
      stack
        input id=\"name\" value=name change=rename label=\"Username\"
        box id=\"badge\"
"), "box", 0, Stage::Checking),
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
  state sent = false
  action rename(text: string)
    name = text
  action send
    sent = true
  view
    column
      stack
        box id=\"badge\"
        input id=\"name\" value=name change=rename label=\"Username\"
"),
};
