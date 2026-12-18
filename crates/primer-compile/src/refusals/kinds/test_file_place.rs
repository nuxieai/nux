#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 269;
pub(crate) const WHOLE_FILE: bool = true;

/// PROPOSED (UNIV-6820): a test file in a folder under the Experience's,
/// where `nux check` would read it and never run its tests. Refused about
/// the whole file, whose tests are not checked.
pub const TEST_FILE_PLACE: Kind = Kind {
    id: "test_file.place",
    unit: Unit::Place,
    rule: "A test file sits beside the root's file, `main.pr`: `main.test.pr`, and any other file there whose name ends in `.test.pr`. `nux check` runs the tests of those files and of no others.",
    fix: "Move the file beside `main.pr`.",
    wrong: wrong_in(&[File { path: "main.pr", text: "\
event client started()

component App
  on started
    finish
  action finish
    exit
" }, File { path: "tests/main.test.pr", text: "\
test \"starting ends it\"
  event started
  expect ended
" }], "tests/main.test", "", 0, Stage::Checking),
    right: &[File { path: "main.pr", text: "\
event client started()

component App
  on started
    finish
  action finish
    exit
" }, File { path: "main.test.pr", text: "\
test \"starting ends it\"
  event started
  expect ended
" }],
};
