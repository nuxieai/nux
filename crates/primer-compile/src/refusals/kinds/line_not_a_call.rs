#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 195;
pub(crate) const READER: bool = true;

/// PROPOSED: a line of an action that names no action and calls nothing.
pub const LINE_NOT_A_CALL: Kind = Kind {
    id: "line.not_a_call",
    unit: Unit::Place,
    rule: "A line of an action runs one thing, by its name or by a call: `leave`, `choose(annual)`.",
    fix: "Name the action to run, or call it: `choose(annual)`.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    \"home\"
  view
    for e in stack(nav) key=e.id
      Home

component Home
"), "\"home\"", 0, Stage::Checking),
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
"),
};
