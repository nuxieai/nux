#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 184;
pub(crate) const READER: bool = true;
pub(crate) const WRITTEN: &[&str] = &["GivenQuoted", "TakeQuotedName", "ExpectTextForm", "ExpectSentForm", "ExpectSentQuoted", "ExpectNotSentFields", "ExpectCalledForm", "ExpectCalledQuoted", "ExpectNotCalledFields"];

/// PROPOSED: a form missing a word, a name, a value or a mark it takes at
/// that place.
pub const SYNTAX_EXPECTED: Kind = Kind {
    id: "syntax.expected",
    unit: Unit::Place,
    rule: "Each form takes its words, names, values and marks in one order, and where it takes one, that comes next: `state count = 1`, `use Plan from \"plans\"`, `nav = back(nav)`.",
    fix: "Write what the form takes at this place.",
    wrong: wrong(main!("\
component App
  state count 1
"), "1", 0, Stage::Checking),
    right: main!("\
component App
  state count = 1
"),
};
