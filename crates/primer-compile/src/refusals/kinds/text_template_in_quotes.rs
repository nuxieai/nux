#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 288;
pub(crate) const READER: bool = true;

/// PROPOSED: `${` in quoted text, which shows as those characters. Refused
/// once for each text, over its first `${` to its closing `}`.
pub const TEXT_TEMPLATE_IN_QUOTES: Kind = Kind {
    id: "text.template_in_quotes",
    unit: Unit::Place,
    rule: "Quoted text is shown as written, so `${` in it is never a value; a value is shown in a template, written between backticks: `` `Only ${price}` ``. `\\$` writes the character `$`.",
    fix: "Write the text between backticks to show the value, or write `\\${` to show the characters.",
    wrong: wrong(main!("\
component App
  state price = 4
  derive label = \"Only ${price}\"
"), "${price}", 0, Stage::Checking),
    right: main!("\
component App
  state price = 4
  derive label = `Only ${price}`
"),
};
