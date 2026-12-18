#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const READER: bool = true;

/// A `person` written inside a component, an action, a view, a field list or
/// another block rather than at the top of the root file.
pub const PERSON_PLACE: Kind = Kind {
    id: "person.place",
    unit: Unit::Place,
    rule: "A `person` is written at the top of the Experience's root file, never inside a component, an action, a view or another block.",
    fix: "Move the `person` to the top of the root file, with no indentation.",
    wrong: wrong(main!("\
use access from \"nuxie/person\"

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

component Card
  props
    paid: boolean
  view
    if paid
      text \"Pro\"
    else
      text \"Free\"
"), "person \"Subscriber\"", 0, Stage::Checking),
    right: main!("\
use access from \"nuxie/person\"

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
"),
};
