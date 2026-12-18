#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

/// PROPOSED (UNIV-8102): a `preview` naming the root component.
pub const PREVIEW_ROOT: Kind = Kind {
    id: "preview.root",
    unit: Unit::Place,
    rule: "The root component is the Experience itself and takes no `preview`: write previews for the components the Experience shows.",
    fix: "Preview a component the Experience shows instead of the root.",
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

preview \"Start\"
  App
"), "App", 1, Stage::Checking),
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
