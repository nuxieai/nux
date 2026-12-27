#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 155;

/// PROPOSED: a component's own code (its state's start and its actions)
/// reads only its props and its own state in a plan; the checker lets it
/// read what the host answers and `app.open`.
pub const COMPONENT_READS_ROOT: Kind = Kind {
    id: "component.reads_root",
    unit: Unit::Place,
    rule: "A component's own code reads its props and its own state. What a host answers is read in the root and handed to the component as a prop.",
    fix: "Read it in the root and hand it to the component as a prop.",
    wrong: wrong(main!("\
resource plan_name: option<string>  needs server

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
  state plan = \"\"
  action check
    plan = match plan_name { case some(known) => known, case none => \"free\" }
"), "plan_name", 1, Stage::Writing),
    right: main!("\
resource plan_name: option<string>  needs server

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
      Home(known=match plan_name { case some(known) => known, case none => \"free\" })

component Home
  props
    known: string
  state plan = \"\"
  action check
    plan = known
"),
};
