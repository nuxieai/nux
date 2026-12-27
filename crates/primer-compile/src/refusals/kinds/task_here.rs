#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 58;

/// A timed task whose action needs `ui` or `device` must choose either
/// `needs ui` on the task (foreground timer) or `within <dur> [else <act>]` on
/// its schedule (wall-clock timer with finite owed delivery); and a `change`
/// task whose `when` requires `not app.open` cannot run a `ui` action.
pub const TASK_HERE: Kind = Kind {
    id: "task.here",
    unit: Unit::Place,
    rule: "A timed task (`after`, `after(next)`, or `every`) whose action needs `ui` or `device` must choose either `needs ui` on the task (a foreground timer that ticks only while the app is open) or `within <dur> [else <act>]` on its schedule (a wall-clock timer with finite owed delivery). A `change` task whose `when` requires `not app.open` cannot run an action that needs `ui`.",
    fix: "Add `needs ui` on the task for a foreground timer (`task show  when ready  needs ui`), or add `within <dur>` on the schedule for owed delivery (`after(10m, open)  within 6h`).",
    wrong: wrong(main!("\
routes nav
  home \"/\"

component App
  state ready = false
  task show  when ready
    after(10m, open)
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
  task show  when ready  needs ui
    after(10m, open)
  action open
    ready = false
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
"),
};
