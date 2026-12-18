#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 234;
pub(crate) const READER: bool = true;
pub(crate) const WRITTEN: &[&str] = &["SomeOfOption"];

/// An option of an option: `option<option<T>>`, `option<T?>` or
/// `option<T>?`.
pub const OPTION_NESTED: Kind = Kind {
    id: "option.nested",
    unit: Unit::Place,
    rule: "An `option<T>` holds a value or `none`, and the value it holds is never itself an option.",
    fix: "Write the option once: `option<string>`.",
    wrong: wrong(main!("\
component App
  state picked: option<option<string>> = none
"), "option<string>", 0, Stage::Checking),
    right: main!("\
component App
  state picked: option<string> = none
"),
};
