#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

/// PROPOSED (UNIV-8102): a prop value in a `preview` that is not written
/// out (for example a resource, `app.open`, `since`, a `derive` that reads
/// from the host, or a worked-out expression).
pub const PREVIEW_VALUE: Kind = Kind {
    id: "preview.value",
    unit: Unit::Place,
    rule: "A prop value in a `preview` is written out: a literal, a shape made by name, a list of these, or a top-level `derive` that reads no resource or clock.",
    fix: "Write the value out as a literal, a shape made by name, a list of these, or a top-level `derive` built from them.",
    wrong: wrong(main!("\
use device from \"nux/app\"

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
      Card(on=device.onLine)

component Card
  props
    on: boolean
  view
    text (on ? \"Online\" : \"Offline\")

preview \"Online\"
  Card(on=device.onLine)
"), "device", 2, Stage::Checking),
    right: main!("\
use device from \"nux/app\"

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
      Card(on=device.onLine)

component Card
  props
    on: boolean
  view
    text (on ? \"Online\" : \"Offline\")

preview \"Online\"
  Card(on=true)
"),
};
