#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 70;

/// What an `event server` runs, through what it calls, shows a component.
pub const EVENT_AWAY: Kind = Kind {
    id: "event.away",
    unit: Unit::Place,
    rule: "An event the server receives can arrive while she is away, so its action shows no component.",
    fix: "Set a state in the action, and show the component from a task that waits for her: `task show when asked and here` with `change(open)`.",
    wrong: wrong(main!("\
routes nav
  sorry \"/\"

event server refunded()

component App
  on refunded
    begin
  action begin
    nav = push(nav, path(\"sorry\"))
  view
    for e in stack(nav) key=e.id
      Sorry

component Sorry
  view
    column
      text \"Your refund is on its way\"
"), "begin", 0, Stage::Checking),
    right: main!("\
routes nav
  sorry \"/\"

event server refunded()

component App
  state asked = false
  on refunded
    begin
  action begin
    asked = true
  task show  when asked and here
    change(open)
  action open
    nav = push(nav, path(\"sorry\"))
  view
    for e in stack(nav) key=e.id
      Sorry

component Sorry
  view
    column
      text \"Your refund is on its way\"
"),
};
