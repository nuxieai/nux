#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 278;
pub(crate) const WHOLE_FILE: bool = true;

/// PROPOSED: a file handed in under the path of a library the compiler ships.
/// Refused about the whole file.
pub const FILE_LIBRARY_PATH: Kind = Kind {
    id: "file.library_path",
    unit: Unit::Place,
    rule: "A file of an Experience never takes a path under the reserved `nux/` or `nuxie/` library namespaces, such as `nux/app` or `nuxie/person`.",
    fix: "Give the file another path.",
    wrong: wrong_in(&[File { path: "main.pr", text: "\
component App
" }, File { path: "nuxie/person.pr", text: "\
shape Level
  low: number
" }], "nuxie/person", "", 0, Stage::Checking),
    right: &[File { path: "main.pr", text: "\
component App
" }, File { path: "person.pr", text: "\
shape Level
  low: number
" }],
};
