#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 59;

/// A timed task whose `when` or `key` reads device-only state must declare
/// `needs device` (or `needs ui`) so on-device arming is explicit.
pub const TASK_DEVICE_TIMER: Kind = Kind {
    id: "task.device_timer",
    unit: Unit::Place,
    rule: "A timed task (`after`, `after(next)`, or `every`) whose `when` or `key` reads device-only state (such as `device.onLine` or a `product`) cannot be armed by the server while away and must declare `needs device` (or `needs ui`).",
    fix: "Add `needs device` (or `needs ui, device`) on the task to make on-device arming explicit, or use `change(...)` to copy the device read into persisted state.",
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
  task later  when pro.owned  needs device
    after(10s, leave)
  action leave
    exit
"),
};
