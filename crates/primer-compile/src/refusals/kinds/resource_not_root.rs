#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 93;

/// PROPOSED: a `resource` that asks a source outside the root. The root
/// asks it and holds its answer.
pub const RESOURCE_NOT_ROOT: Kind = Kind {
    id: "resource.not_root",
    unit: Unit::Place,
    rule: "A `resource` that asks a source is declared in the root, which asks it and holds its answer. A component reads it through a prop the root hands it: `taken=taken`.",
    fix: "Move the resource to the root, and hand a component what it needs of it as a prop.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

shape Free
  ok: boolean

source check(name: string): Free  needs server

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  resource free = check(name=\"ada\")
"), "resource free = check(name=\"ada\")", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

shape Free
  ok: boolean

source check(name: string): Free  needs server

component App
  resource free = check(name=\"ada\")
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
