#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 217;
pub(crate) const WHOLE_FILE: bool = true;

/// PROPOSED: a file handed in under a path longer than
/// [`crate::limits::MAX_PATH_BYTES`]. Refused about the whole file, which is
/// not read.
pub const LIMIT_PATH_BYTES: Kind = Kind {
    id: "limit.path_bytes",
    unit: Unit::Place,
    rule: "A file's path, as handed to the compiler, is at most 1024 bytes.",
    fix: "Give the file a shorter path.",
    wrong: Example { files: &[File { path: "main.pr", text: "\
component App
" }, File { path: LONG_PATH, text: "\
shape Level
  low: number
" }], root: "main", at: Mark { file: LONG_PATH, text: "", nth: 0 }, stage: Stage::Checking, padding: 0, assets: &[], drawings: &[], libraries: &[], standalone: false, catalog: None, declared_capabilities: None },
    right: &[File { path: "main.pr", text: "\
component App
" }, File { path: "levels.pr", text: "\
shape Level
  low: number
" }],
};
