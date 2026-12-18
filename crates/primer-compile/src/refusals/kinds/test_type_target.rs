#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 131;

/// A `type` step that names an element that is not an `input`: nothing takes the text.
pub const TEST_TYPE_TARGET: Kind = Kind {
    id: "test.type_target",
    unit: Unit::Place,
    rule: "`type` types into an `input`, named by its `id`.",
    fix: "Name an `input`'s `id`. For an element with `press=`, write `tap`.",
    wrong: wrong_in(tested!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state name = \"\"
  state sent = false
  action rename(text: string)
    name = text
  action send
    sent = true
  view
    column
      input id=\"name\" value=name change=rename label=\"Username\"
      text name id=\"shown\"
", "\
test \"the name is typed\"
  event started
  type \"shown\" \"ada\"
"), "main.test", "\"shown\"", 0, Stage::Checking),
    right: tested!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state name = \"\"
  state sent = false
  action rename(text: string)
    name = text
  action send
    sent = true
  view
    column
      input id=\"name\" value=name change=rename label=\"Username\"
      text name id=\"shown\"
", "\
test \"the name is typed\"
  event started
  type \"name\" \"ada\"
"),
};
