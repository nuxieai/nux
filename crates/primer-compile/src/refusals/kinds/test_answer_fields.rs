#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 253;

/// PROPOSED: a step that answers a send giving a field its answer does
/// not carry, a field twice, or leaving one out; or a failure given a field
/// a failure does not carry.
pub const TEST_ANSWER_FIELDS: Kind = Kind {
    id: "test.answer_fields",
    unit: Unit::Place,
    rule: "A step that answers a send gives each field of its answer, by name and once: `ask answers note=\"hi\"`. A step that fails one gives any of `reason` and `message`: `ask fails \"timeout\" reason=\"busy\"`.",
    fix: "Give each field the answer carries, once, by its name.",
    wrong: wrong_in(tested!("\
routes nav
  home \"/\"

event client started()

shape Asked
  note: string

send ask(): Asked  needs client

component App
  mutation asked: Asked  then got
  on started
    open
  action open
    send asked = ask()
    nav = push(nav, path(\"home\"))
  action got
    exit
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    column
      button id=\"close\" press=close
        text \"Close\"
", "\
test \"it answers\"
  event started
  ask answers note=\"x\" reason=\"y\"
"), "main.test", "reason", 0, Stage::Checking),
    right: tested!("\
routes nav
  home \"/\"

event client started()

shape Asked
  note: string

send ask(): Asked  needs client

component App
  mutation asked: Asked  then got
  on started
    open
  action open
    send asked = ask()
    nav = push(nav, path(\"home\"))
  action got
    exit
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    column
      button id=\"close\" press=close
        text \"Close\"
", "\
test \"it answers\"
  event started
  ask answers note=\"x\"
"),
};
