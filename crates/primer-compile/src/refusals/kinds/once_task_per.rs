#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 73;
pub(crate) const READER: bool = true;

/// `once(…)` with `per=` on a task's `change`.
pub const ONCE_TASK_PER: Kind = Kind {
    id: "once.task_per",
    unit: Unit::Place,
    rule: "On a task, `once` is once ever for her. A span of time on a condition is written into the condition, where the author says what happens when it is still true at the end of the span.",
    fix: "Write `change(once(begin))`, or put the time in the condition: `resource offered = count(\"winback_offered\", within=90d)` and `derive due = lapsed and offered == 0`, with `task start when due`.",
    wrong: wrong(main!("\
component App
  state greeted = false
  task greet  when here
    change(once(begin, per=7d))
  action begin
    greeted = true
"), "per=7d", 0, Stage::Checking),
    right: main!("\
component App
  state greeted = false
  task greet  when here
    change(once(begin))
  action begin
    greeted = true
"),
};
