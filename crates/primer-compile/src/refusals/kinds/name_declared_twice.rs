#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 3;
pub(crate) const AT_EACH_PLACE: bool = true;
pub(crate) const WRITTEN: &[&str] = &["RowNameTwice", "LetTwice", "TopTwice", "TokenTwice", "MemberTwice", "FieldTwice", "ParameterTwice", "UseTwice", "TestTwice", "TakeTwice", "PreviewTwice", "PersonTwice"];

pub const NAME_DECLARED_TWICE: Kind = Kind {
    id: "name.declared_twice",
    unit: Unit::Place,
    rule: "A name is declared once where it lives: each member of a component, each declaration at the top of a file with those it brings in, and each test has a name of its own.",
    fix: "Rename one of them.",
    wrong: wrong(main!("\
component App
  state total = 1
  state total = 2
"), "total", 1, Stage::Checking),
    right: main!("\
component App
  state total = 1
  state count = 2
"),
};
