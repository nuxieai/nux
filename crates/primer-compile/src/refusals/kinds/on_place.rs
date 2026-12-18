#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 64;

/// An `on` line in a component that is not the root.
pub const ON_PLACE: Kind = Kind {
    id: "on.place",
    unit: Unit::Place,
    rule: "An `on` line is written in the root, the one component every Experience starts in.",
    fix: "Move `on signed_up` to the root, and pass what a component needs to it as a prop.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client signed_up()

component App
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state seen = false
  on signed_up
    begin
  action begin
    seen = true
  view
    column
      text \"Welcome\"
"), "on signed_up", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client signed_up()

component App
  on signed_up
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column
      text \"Welcome\"
"),
};
