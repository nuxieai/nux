#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

/// PROPOSED (UNIV-8102): a value given to an `action` prop in a `preview`.
pub const PREVIEW_ACTION: Kind = Kind {
    id: "preview.action",
    unit: Unit::Place,
    rule: "An `action` prop does nothing in a `preview`, so leave it out of the use.",
    fix: "Remove this `action` prop from the `preview`.",
    wrong: wrong(main!("\
routes nav
  card \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"card\"))
  action close
    exit
  view
    for e in stack(nav) key=e.id
      Card(name=\"Yearly\", press=close)

component Card
  props
    name: string
    press: action
  view
    button press=press
      text name

preview \"Yearly\"
  Card(name=\"Yearly\", press=close)
"), "press=close", 1, Stage::Checking),
    right: main!("\
routes nav
  card \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"card\"))
  action close
    exit
  view
    for e in stack(nav) key=e.id
      Card(name=\"Yearly\", press=close)

component Card
  props
    name: string
    press: action
  view
    button press=press
      text name

preview \"Yearly\"
  Card(name=\"Yearly\")
"),
};
