#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 277;
pub(crate) const WHOLE_FILE: bool = true;

/// PROPOSED: a file handed in twice. Refused about the second.
pub const FILE_TWICE: Kind = Kind {
    id: "file.twice",
    unit: Unit::Place,
    rule: "Each file of an Experience is handed in once, under a path of its own.",
    fix: "Hand each file in once, each under a path of its own.",
    wrong: wrong_in(&[File { path: "main.pr", text: "\
component App
" }, File { path: "levels.pr", text: "\
shape Level
  low: number
" }, File { path: "levels.pr", text: "\
shape Size
  small: number
" }], "levels", "", 0, Stage::Checking),
    right: &[File { path: "main.pr", text: "\
component App
" }, File { path: "levels.pr", text: "\
shape Level
  low: number
" }, File { path: "sizes.pr", text: "\
shape Size
  small: number
" }],
};
