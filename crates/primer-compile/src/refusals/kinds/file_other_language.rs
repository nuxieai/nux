#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 279;
pub(crate) const READER: bool = true;
pub(crate) const WHOLE_FILE: bool = true;

/// PROPOSED: a file written in another language: at least two lines at
/// its top, none read as Nux, and the first a form another language
/// writes a declaration with. Refused once, about the whole file, which is
/// not read, in place of a refusal for each line.
pub const FILE_OTHER_LANGUAGE: Kind = Kind {
    id: "file.other_language",
    unit: Unit::Place,
    rule: "A `.pr` file is written in Nux: each line at its top is a `use` or a declaration, `component`, `shape`, `resource`, `send`, `fn` or `derive`, with what it holds indented two spaces beneath it.",
    fix: "Write the file in Nux: start it with the `use` lines it needs, then its declarations, such as `component App`, each holding its lines indented two spaces beneath it.",
    wrong: wrong_in(main!("\
import { useState } from \"react\"
export default function App() {
  return null
}
"), "main", "", 0, Stage::Reading),
    right: main!("\
component App
"),
};
