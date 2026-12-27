#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 59;

/// A timed task whose `when` or `key` reads client-only state must declare
/// `needs client` (or `needs ui`) so client-side arming is explicit.
pub const TASK_DEVICE_TIMER: Kind = Kind {
    id: "task.device_timer",
    unit: Unit::Place,
    rule: "A timed task (`after`, `after(next)`, or `every`) whose `when` or `key` reads client-only state (such as `device.onLine` or a `product`) cannot be armed by the server while away and must declare `needs client` (or `needs ui`).",
    fix: "Add `needs client` (or `needs ui, client`) on the task to make client-side arming explicit, or use `change(...)` to copy the client read into persisted state.",
    wrong: wrong(main!("\
use product from \"nux/store\"

component App
  resource pro = product(ios=\"app.pro.yearly\", android=\"pro:yearly\")
  task later  when pro.owned
    after(10s, leave)
  action leave
    exit
"), "after(10s, leave)", 0, Stage::Checking),
    right: main!("\
use product from \"nux/store\"

component App
  resource pro = product(ios=\"app.pro.yearly\", android=\"pro:yearly\")
  task later  when pro.owned  needs client
    after(10s, leave)
  action leave
    exit
"),
};
