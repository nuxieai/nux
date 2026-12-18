#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const WRITTEN: &[&str] = &["PreviewPart"];

/// PROPOSED (UNIV-8102): an attribute other than the component's props and
/// `color-scheme` on a use inside a `preview`.
pub const PREVIEW_ATTRIBUTE: Kind = Kind {
    id: "preview.attribute",
    unit: Unit::Place,
    rule: "A use inside a `preview` takes the component's props and an optional `color-scheme=\"dark\"` or `color-scheme=\"light\"`, and nothing else.",
    fix: "Remove this attribute from the `preview`, or declare it as a prop on the component.",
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
  Card(name=\"Yearly\")  width=200
"), "width", 0, Stage::Checking),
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
  Card(name=\"Yearly\")  color-scheme=\"dark\"
"),
};
