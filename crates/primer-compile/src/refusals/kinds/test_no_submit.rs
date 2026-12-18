#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 135;

/// `key "Enter"` into an `input` with no `submit=`: Return runs nothing, and the step proves nothing.
pub const TEST_NO_SUBMIT: Kind = Kind {
    id: "test.no_submit",
    unit: Unit::Place,
    rule: "`key \"Enter\"` runs an `input`'s `submit=` action. This `input` has no `submit=`.",
    fix: "Give the `input` `submit=` with an action, or remove the step.",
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
test \"the name is sent\"
  event started
  type \"name\" key \"Enter\"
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
      input id=\"name\" value=name change=rename submit=send label=\"Username\"
", "\
test \"the name is sent\"
  event started
  type \"name\" key \"Enter\"
"),
};
