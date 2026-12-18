#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 213;
pub(crate) const READER: bool = true;

/// PROPOSED: a time of day out of range or of another form.
pub const TIME_OF_DAY_FORM: Kind = Kind {
    id: "time_of_day.form",
    unit: Unit::Place,
    rule: "A time of day is two digits, `:` and two digits, from `00:00` to `23:59`.",
    fix: "Write it as two digits, `:` and two digits, from `00:00` to `23:59`.",
    wrong: wrong(main!("\
component App
  state due = false
  task evening  when due
    after(next 25:00, leave)
  action leave
    exit
"), "25:00", 0, Stage::Checking),
    right: main!("\
component App
  state due = false
  task evening  when due
    after(next 18:00, leave)
  action leave
    exit
"),
};
