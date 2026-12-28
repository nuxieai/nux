#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 237;
pub(crate) const WRITTEN: &[&str] = &["QuestionDotNever"];

/// `x?.f` where `x` is not an `option<T>`.
pub const OPTION_QUESTION_DOT: Kind = Kind {
    id: "option.question_dot",
    unit: Unit::Place,
    rule: "`?.` reads a field of an `option<Shape>`, giving `none` when the option is `none`. A field of a value that is never `none` is read with `.`.",
    fix: "Read the field with `.` instead of `?.`: this value is never `none`.",
    wrong: wrong(main!("\
shape Who
  plan: string
component App
  state who = Who(plan=\"pro\")
  derive plan = who?.plan
"), "who?.plan", 0, Stage::Checking),
    right: main!("\
shape Who
  plan: string
component App
  state who = Who(plan=\"pro\")
  derive plan = who.plan
"),
};
