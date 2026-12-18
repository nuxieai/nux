#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const READER: bool = true;

/// PROPOSED (UNIV-8102): a `preview` written inside a component, an action,
/// a view, a field list or another block rather than at the top of a file.
pub const PREVIEW_PLACE: Kind = Kind {
    id: "preview.place",
    unit: Unit::Place,
    rule: "A `preview` is written at the top of the file that declares its component, never inside a component, an action, a view or another block.",
    fix: "Move the `preview` to the top of the component's file, with no indentation.",
    wrong: wrong(main!("\
routes nav
  card \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"card\"))
  view
    for e in stack(nav) key=e.id
      Card(name=\"Yearly\")

component Card
  props
    name: string
  view
    text name
  preview \"Yearly\"
    Card(name=\"Yearly\")
"), "preview \"Yearly\"", 0, Stage::Checking),
    right: main!("\
routes nav
  card \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"card\"))
  view
    for e in stack(nav) key=e.id
      Card(name=\"Yearly\")

component Card
  props
    name: string
  view
    text name

preview \"Yearly\"
  Card(name=\"Yearly\")
"),
};
