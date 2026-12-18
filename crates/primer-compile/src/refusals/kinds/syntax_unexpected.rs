#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 0;
pub(crate) const READER: bool = true;

// The first language design's ids.
pub const SYNTAX_UNEXPECTED: Kind = Kind {
    id: "syntax.unexpected",
    unit: Unit::Place,
    rule: "Nux is written in names, numbers, quoted text, templates, colors and its own marks; a character that starts none of them means nothing in Nux.",
    fix: "Remove it, or write in Nux what it was meant to say.",
    wrong: wrong(main!("\
component App
  state count = 1 @
"), "@", 0, Stage::Checking),
    right: main!("\
component App
  state count = 1
"),
};
