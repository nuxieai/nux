#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 267;
pub(crate) const WRITTEN: &[&str] = &["TestFileUse"];

/// PROPOSED (UNIV-6820): anything but a test in a test file, a `use` line
/// among them, refused where it is written.
pub const TEST_FILE_HOLDS: Kind = Kind {
    id: "test_file.holds",
    unit: Unit::Place,
    rule: "A test file holds its tests and the lines that set what every test in it starts with: `size`, `prefer` and `text-size`. What they run is declared in the Experience's other files, and a test finds every name as the root's file does, so a test file has no `use` line.",
    fix: "Move this to a file of the Experience, such as `main.pr`.",
    wrong: wrong_in(&[File { path: "main.pr", text: "\
event client started()

component App
  on started
    finish
  action finish
    exit
" }, File { path: "main.test.pr", text: "\
component Banner
  view
    column
      text \"Welcome back\"

test \"starting ends it\"
  event started
  expect ended
" }], "main.test", "component", 0, Stage::Checking),
    right: &[File { path: "main.pr", text: "\
event client started()

component App
  on started
    finish
  action finish
    exit

component Banner
  view
    column
      text \"Welcome back\"
" }, File { path: "main.test.pr", text: "\
test \"starting ends it\"
  event started
  expect ended
" }],
};
