#[allow(unused_imports)]
use primer_plan::property::words::{CHANGE, ITALIC, SUBMIT, VALUE};
#[allow(unused_imports)]
use crate::syntax::{Operator, Side, Unit};
#[allow(unused_imports)]
use super::super::*;
#[allow(unused_imports)]
use super::super::examples::*;

pub(crate) const ORDER: u32 = 8;

pub(crate) const EVERY: &str = "every";

/// A task's `when <condition>`, and a resource's.
pub(crate) const WHEN: &str = "when";

pub(crate) const AFTER: &str = "after";

/// `after(next 18:00, mark_ready)`: before a time of day.
pub(crate) const NEXT: &str = "next";

/// The lines of a task's schedule.
pub(crate) const SCHEDULES: &[&str] = &[AFTER, EVERY, CHANGE];

pub(crate) const WORDS: &[Word] = &[
    word(WHEN, Place::Task, "After a task's name, the condition that arms it. An action arms a task by writing what the condition reads.", EVENING),
    word(KEY, Place::Task, "After `when`, a value: when it changes, the task starts again from now.", STREAK),
    word(
        AFTER,
        Place::Task,
        "Runs the action once, a length of time after the task is armed, `after(6h, give_up)`, or at the next time of day, `after(next 18:00, mark_ready)`.",
        EVENING,
    ),
    word(NEXT, Place::Task, "In `after`, before a time of day: the next time the person's clock shows it.", EVENING),
    word(EVERY, Place::Task, "Runs the action again each length of time while the task is armed: `every(1h, check)`.", STREAK),
    word(CHANGE, Place::Task, "Runs the action when the task's `when` becomes true, and again when its key changes.", EVENING),
    word(ONCE, Place::Task, "Around the action of a root task that starts an Experience: runs it once ever for her.", GREETED),
];
