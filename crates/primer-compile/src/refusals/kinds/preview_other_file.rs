#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const WRITTEN: &[&str] = &["PreviewOtherFile"];

/// PROPOSED (UNIV-8102): a `preview` naming a component declared in another
/// file.
pub const PREVIEW_OTHER_FILE: Kind = Kind {
    id: "preview.other_file",
    unit: Unit::Place,
    rule: "A `preview` belongs in the file that declares its component, not in another file that brings it in with `use`.",
    fix: "Move this `preview` to the file that declares the component.",
    wrong: wrong_in(&[File { path: "main.pr", text: "\
use Card from \"card\"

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

preview \"Yearly\"
  Card(name=\"Yearly\")
" }, File { path: "card.pr", text: "\
component Card
  props
    name: string
  view
    text name
" }], "main", "Card", 2, Stage::Checking),
    right: &[File { path: "main.pr", text: "\
use Card from \"card\"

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
" }, File { path: "card.pr", text: "\
component Card
  props
    name: string
  view
    text name

preview \"Yearly\"
  Card(name=\"Yearly\")
" }],
};
