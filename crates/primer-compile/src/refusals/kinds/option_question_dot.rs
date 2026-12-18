#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 237;
pub(crate) const WRITTEN: &[&str] = &["QuestionDot", "QuestionDotNever"];

/// `x?.f`: a field of an option is read inside `case some(x)`.
pub const OPTION_QUESTION_DOT: Kind = Kind {
    id: "option.question_dot",
    unit: Unit::Place,
    rule: "A field of an `option<T>` is read inside a `match`, in `case some(x)`, where `x` is the value it holds: `match who { case some(who) => who.plan, case none => \"free\" }`. `?.` is not read.",
    fix: "Take the option apart with `match` and read the field with `.` in `case some(x)`.",
    wrong: wrong(main!("\
shape Who
  plan: string
component App
  state who: option<Who> = none
  derive plan = who?.plan
"), "who?.plan", 0, Stage::Checking),
    right: main!("\
shape Who
  plan: string
component App
  state who: option<Who> = none
  derive plan = match who { case some(who) => some(who.plan), case none => none }
"),
};
