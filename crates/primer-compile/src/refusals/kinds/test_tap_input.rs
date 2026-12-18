#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 132;

/// A `tap` step that names an `input`: a tap on a field runs no action.
pub const TEST_TAP_INPUT: Kind = Kind {
    id: "test.tap_input",
    unit: Unit::Place,
    rule: "`tap` presses an element with `press=`. An `input` is typed into.",
    fix: "Write `type \"…\" \"…\"` with the `input`'s `id` and the text. No tap comes first.",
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
", "\
test \"the name is typed\"
  event started
  tap \"name\"
  type \"name\" \"ada\"
"), "main.test", "\"name\"", 0, Stage::Checking),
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
", "\
test \"the name is typed\"
  event started
  type \"name\" \"ada\"
"),
};
