#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 77;

/// `persist` on a state of a component that is not the root.
pub const PERSIST_ROOT: Kind = Kind {
    id: "persist.root",
    unit: Unit::Place,
    rule: "Only a state of the root can be marked `persist`: a component's own state is thrown away when the component closes.",
    fix: "Move the state to the root and hand the component its value as a prop, or remove `persist`.",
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
  state open = false  persist
"), "persist", 0, Stage::Checking),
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
  state open = false
"),
};
