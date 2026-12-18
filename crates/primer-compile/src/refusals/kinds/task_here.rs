#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 58;

// The redesign's new ids (section 15).
/// PROPOSED: a task that needs the person's device, whose `when` can hold
/// while they are away: its action shows a component or makes a `send
/// client`, or its `when`, key or action reads what only their device
/// knows.
pub const TASK_HERE: Kind = Kind {
    id: "task.here",
    unit: Unit::Place,
    rule: "A task that needs the person's device is one whose action shows a component or makes a `send client`, or whose `when` or action reads what only their device knows, such as a product's `owned` or `device.onLine`. Its `when` cannot hold while they are away. Reading `here` is not enough: `ready or here` and `not here` can both hold while they are away, and a `derive` is not looked into.",
    fix: "Add `and here` to the task's `when`: `when ready and here`.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

component App
  state ready = false
  task show  when ready
    change(open)
  action open
    ready = false
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
"), "ready", 1, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

component App
  state ready = false
  task show  when ready and here
    change(open)
  action open
    ready = false
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
"),
};
