#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 215;
pub(crate) const READER: bool = true;

/// PROPOSED: text that holds the character numbered 0.
pub const TEXT_ZERO_CHARACTER: Kind = Kind {
    id: "text.zero_character",
    unit: Unit::Place,
    rule: "Text holds no character numbered 0.",
    fix: "Remove the character numbered 0 from the text.",
    wrong: wrong(main!("\
component App
  state greeting = \"Hi\0\"
"), "\"Hi\0", 0, Stage::Checking),
    right: main!("\
component App
  state greeting = \"Hi\"
"),
};
