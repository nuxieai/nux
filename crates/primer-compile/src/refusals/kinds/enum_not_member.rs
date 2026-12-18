#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 242;
pub(crate) const WRITTEN: &[&str] = &["ValueNotMember", "TextNotMember", "CompareNotMember", "AttributeNotMember", "FailsNotMember", "LookNotMember"];

/// A value where a place takes one of an enum's values, which is none of
/// them: `plan == \"anual\"`, a bare word that names nothing, a failure's
/// code that is no code, a word an attribute or a style property does not
/// take, or a color that is no token of the theme.
pub const ENUM_NOT_MEMBER: Kind = Kind {
    id: "enum.not_member",
    unit: Unit::Place,
    rule: "A value of an `enum<…>` is one of its values, quoted and written exactly as listed; an attribute or a style property that takes words, such as `presentation=` or `align-items=`, takes one of its own, and a color names a token of the `theme`.",
    fix: "Write one of the values the place takes.",
    wrong: wrong(main!("\
component App
  state plan: enum<\"annual\", \"monthly\"> = \"anual\"
"), "\"anual\"", 0, Stage::Checking),
    right: main!("\
component App
  state plan: enum<\"annual\", \"monthly\"> = \"annual\"
"),
};
