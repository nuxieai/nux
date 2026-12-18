#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 134;

/// A `type` step that presses a key other than Return: Return is the one key a field reports.
pub const TEST_KEY: Kind = Kind {
    id: "test.key",
    unit: Unit::Place,
    rule: "A `type` step presses one key, `key \"Enter\"`: Return in the field, which runs its `submit=` action.",
    fix: "Write `type \"<id>\" key \"Enter\"`, or type the text itself as `type \"<id>\" \"<text>\"`.",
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
      input id=\"name\" value=name change=rename submit=send label=\"Username\"
", "\
test \"the name is sent\"
  event started
  type \"name\" key \"Tab\"
"), "main.test", "\"Tab\"", 0, Stage::Checking),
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
      input id=\"name\" value=name change=rename submit=send label=\"Username\"
", "\
test \"the name is sent\"
  event started
  type \"name\" key \"Enter\"
"),
};
