#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const READER: bool = true;

/// A `person` whose body holds a line other than a `given` line (or a `given`
/// line that does not set a root `resource` or one of its fields to `none`,
/// a boolean, a number, or quoted text).
pub const PERSON_BODY: Kind = Kind {
    id: "person.body",
    unit: Unit::Place,
    rule: "A `person` holds zero or more `given` lines (`given <read> = <value>` or `given <read>.<field> = <value>`), with no steps, checks or other lines.",
    fix: "Keep only `given` lines beneath the `person` heading, setting a root `resource` or one of its fields to `true`, `false`, a number, quoted text or `none`.",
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
  event opened
"), "event opened", 0, Stage::Checking),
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
