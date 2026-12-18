#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 235;
pub(crate) const READER: bool = true;
pub(crate) const WRITTEN: &[&str] = &["QuestionMark"];

/// A type written with `?` after it, `string?`: a value that may be
/// missing has the type `option<string>`.
pub const OPTION_QUESTION_MARK: Kind = Kind {
    id: "option.question_mark",
    unit: Unit::Place,
    rule: "A value that may be missing has the type `option<T>`: `state picked: option<string> = none`. A `?` after a type is not read.",
    fix: "Write the type as `option<T>`, with the type before the `?` inside the brackets.",
    wrong: wrong(main!("\
component App
  state picked: string? = none
"), "string?", 0, Stage::Checking),
    right: main!("\
component App
  state picked: option<string> = none
"),
};
