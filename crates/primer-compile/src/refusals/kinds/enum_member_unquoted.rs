#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 232;
pub(crate) const READER: bool = true;
pub(crate) const WRITTEN: &[&str] = &["EnumMemberUnquoted"];

/// `enum<annual, monthly>` or `enum<>`: the values of an enum written in
/// place, each quoted text, and at least one.
pub const ENUM_MEMBER_UNQUOTED: Kind = Kind {
    id: "enum.member_unquoted",
    unit: Unit::Place,
    rule: "The values of an `enum<…>` are quoted text, at least one, a comma between each two: `enum<\"annual\", \"monthly\">`.",
    fix: "Write the values it holds inside `enum<` and `>`, each in quotes, separated by commas.",
    wrong: wrong(main!("\
component App
  state plan: enum<annual, monthly> = \"annual\"
"), "annual", 0, Stage::Checking),
    right: main!("\
component App
  state plan: enum<\"annual\", \"monthly\"> = \"annual\"
"),
};
