#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 241;
pub(crate) const READER: bool = true;
pub(crate) const WRITTEN: &[&str] = &["ValueUnquoted", "AttributeUnquoted", "AttributeNoneUnquoted", "FailsUnquoted", "LookUnquoted", "ThemeUnquoted"];

/// A bare word where a place takes one of an enum's values, which names
/// nothing in reach and is one of them: `plan == annual`, `fails offline`;
/// and a word, a unit or a function a style property takes in quotes,
/// written bare: `align-items=center`, `width=100%`, `color=ink`; and a
/// frame's curve written bare, `animation-timing-function=ease-out`.
pub const VALUE_UNQUOTED: Kind = Kind {
    id: "value.unquoted",
    unit: Unit::Place,
    rule: "A word a place takes as text is written in quotes, `\"annual\"`, in a value, an attribute, a style, a rule, a test and a failure's code: a bare word is a name. So is a look's unit or function, `\"100%\"`, `\"1.5rem\"`, and a token's `\"light-dark(#fff, #000)\"`.",
    fix: "Put the value in quotes.",
    wrong: wrong(main!("\
component App
  state plan: enum<\"annual\", \"monthly\"> = annual
"), "annual", 1, Stage::Checking),
    right: main!("\
component App
  state plan: enum<\"annual\", \"monthly\"> = \"annual\"
"),
};
