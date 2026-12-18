#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 1;

pub const USE_NOT_FOUND: Kind = Kind {
    id: "use.not_found",
    unit: Unit::Place,
    rule: "A `use` names a file of the Experience by its path from the Experience's folder, without `.pr`, or a library shipped under `nux/` or `nuxie/`.",
    fix: "Correct the path. Paths start at the Experience's folder and leave out `.pr`; `nux/…` or `nuxie/…` names a library the compiler ships.",
    wrong: wrong(&[File { path: "main.pr", text: "\
use twice from \"helpres\"

component App
  derive four = twice(2)
" }, File { path: "helpers.pr", text: "\
fn twice(n: number): number = n * 2
" }], "\"helpres\"", 0, Stage::Checking),
    right: &[File { path: "main.pr", text: "\
use twice from \"helpers\"

component App
  derive four = twice(2)
" }, File { path: "helpers.pr", text: "\
fn twice(n: number): number = n * 2
" }],
};
