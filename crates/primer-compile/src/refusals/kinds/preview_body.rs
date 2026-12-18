#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

/// PROPOSED (UNIV-8102): a `preview` whose body is not one use of a
/// component declared in the same file (for example two lines, a tag, or an
/// `if` / `for` / `match`).
pub const PREVIEW_BODY: Kind = Kind {
    id: "preview.body",
    unit: Unit::Place,
    rule: "A `preview` holds one use of a component declared in the same file, indented beneath its heading, with no `if`, `for`, `match` or extra lines.",
    fix: "Write one use of a component declared in this file beneath the `preview` line.",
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
  column
    text \"Yearly\"
"), "column", 0, Stage::Checking),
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
