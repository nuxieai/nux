#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 233;
pub(crate) const READER: bool = true;
pub(crate) const WRITTEN: &[&str] = &["EnumMemberTwice"];

/// `enum<\"annual\", \"monthly\", \"annual\">`: a value written twice in one
/// enum.
pub const ENUM_MEMBER_TWICE: Kind = Kind {
    id: "enum.member_twice",
    unit: Unit::Place,
    rule: "Each value of an `enum<…>` is written once.",
    fix: "Remove the second one.",
    wrong: wrong(main!("\
component App
  state plan: enum<\"annual\", \"monthly\", \"annual\"> = \"annual\"
"), "\"annual\"", 1, Stage::Checking),
    right: main!("\
component App
  state plan: enum<\"annual\", \"monthly\"> = \"annual\"
"),
};
