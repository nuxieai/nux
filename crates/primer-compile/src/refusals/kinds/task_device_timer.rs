#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 59;

/// PROPOSED: a task whose `when` or key reads what only the person's
/// device knows, timed with `after` or `every`: the server holds the
/// Experience while they are away and does not know when its `when` came
/// true.
pub const TASK_DEVICE_TIMER: Kind = Kind {
    id: "task.device_timer",
    unit: Unit::Place,
    rule: "A task whose `when` reads what only the person's device knows runs with `change`. `after` and `every` count from the moment the `when` became true, and the server does not know that moment.",
    fix: "Use `change` on this task to set state, and time a second task from that state: `task seen  when here and pro.owned`, `change(mark)`, then `task later  when marked`, `after(10s, act)`.",
    wrong: wrong(main!("\
use product from \"nux/store\"

component App
  resource pro = product(ios=\"app.pro.yearly\", android=\"pro:yearly\")
  task later  when here and pro.owned
    after(10s, leave)
  action leave
    exit
"), "after(10s, leave)", 0, Stage::Checking),
    right: main!("\
use product from \"nux/store\"

component App
  resource pro = product(ios=\"app.pro.yearly\", android=\"pro:yearly\")
  state marked = false
  task seen  when here and pro.owned
    change(mark)
  task later  when marked
    after(10s, leave)
  action mark
    marked = true
  action leave
    exit
"),
};
