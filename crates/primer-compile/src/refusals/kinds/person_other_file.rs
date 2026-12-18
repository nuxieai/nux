#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const WRITTEN: &[&str] = &["PersonOtherFile"];

/// A `person` written in a non-root `.pr` file rather than the root file.
pub const PERSON_OTHER_FILE: Kind = Kind {
    id: "person.other_file",
    unit: Unit::Place,
    rule: "A `person` belongs in the Experience's root file (`main.pr`), where the root's `resource`s are declared, not in another `.pr` file.",
    fix: "Move this `person` to the Experience's root file.",
    wrong: wrong_in(&[File { path: "main.pr", text: "\
use access from \"nuxie/person\"
use Card from \"card\"

routes nav
  card \"/\"

event client opened()

component App
  resource pro = access(\"pro\")
  on opened
    begin
  action begin
    nav = push(nav, path(\"card\"))
  view
    for e in stack(nav) key=e.id
      Card(paid=pro)
" }, File { path: "card.pr", text: "\
component Card
  props
    paid: boolean
  view
    if paid
      text \"Pro\"
    else
      text \"Free\"

person \"Subscriber\"
  given pro = true
" }], "card", "person \"Subscriber\"", 0, Stage::Checking),
    right: &[File { path: "main.pr", text: "\
use access from \"nuxie/person\"
use Card from \"card\"

routes nav
  card \"/\"

event client opened()

component App
  resource pro = access(\"pro\")
  on opened
    begin
  action begin
    nav = push(nav, path(\"card\"))
  view
    for e in stack(nav) key=e.id
      Card(paid=pro)

person \"Subscriber\"
  given pro = true
" }, File { path: "card.pr", text: "\
component Card
  props
    paid: boolean
  view
    if paid
      text \"Pro\"
    else
      text \"Free\"
" }],
};
