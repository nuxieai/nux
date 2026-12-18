#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 231;
pub(crate) const READER: bool = true;
pub(crate) const WRITTEN: &[&str] = &["EnumDeclaration"];

/// `enum Plan annual monthly`: a line that declares an enum by a name. An
/// enum is written where it is used, so the line is refused, and the file
/// or component it stands in with it: what its values were is not known.
pub const ENUM_DECLARATION: Kind = Kind {
    id: "enum.declaration",
    unit: Unit::Place,
    rule: "There is no `enum` declaration: a set of text values is written where it is used, its values quoted inside `enum<` and `>`, `state plan: enum<\"annual\", \"monthly\"> = \"annual\"`.",
    fix: "Write the values inside `enum<` and `>`, each in quotes, as the type of each place that holds one, and remove the `enum` line.",
    wrong: wrong(main!("\
enum Plan annual monthly

component App
  state plan: Plan = annual
"), "enum", 0, Stage::Checking),
    right: main!("\
component App
  state plan: enum<\"annual\", \"monthly\"> = \"annual\"
"),
};
