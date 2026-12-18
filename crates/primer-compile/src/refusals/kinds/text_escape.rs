#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 214;
pub(crate) const READER: bool = true;

/// PROPOSED: an escape that writes no character.
pub const TEXT_ESCAPE: Kind = Kind {
    id: "text.escape",
    unit: Unit::Place,
    rule: "Inside quotes and templates, `\\` comes only before `n`, `\"`, `\\`, `` ` `` or `$`, and writes a line break or that character.",
    fix: "Write `\\n`, `\\\"`, `\\\\`, `` \\` `` or `\\$`, or remove the `\\`.",
    wrong: wrong(main!("\
component App
  state greeting = \"Hi\\q\"
"), "\\q", 0, Stage::Checking),
    right: main!("\
component App
  state greeting = \"Hi\\n\"
"),
};
