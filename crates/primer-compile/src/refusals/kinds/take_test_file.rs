#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 270;
pub(crate) const WRITTEN: &[&str] = &["TakeTestFile"];

/// PROPOSED (UNIV-7398): a `take` written in a test file (`.test.pr`).
/// A test file holds tests, never takes.
pub const TAKE_TEST_FILE: Kind = Kind {
    id: "take.test_file",
    unit: Unit::Place,
    rule: "A test file holds tests, never takes: a `take` is written at the top of a file of the Experience that is not a test file, such as `main.pr`.",
    fix: "Move the `take` out of the test file to `main.pr` or another `.pr` file of the Experience.",
    wrong: wrong_in(&[File { path: "main.pr", text: "\
event client started()

component App
  on started
    finish
  action finish
    exit
" }, File { path: "main.test.pr", text: "\
take departure
  event started
  expect ended
" }], "main.test", "take departure", 0, Stage::Checking),
    right: &[File { path: "main.pr", text: "\
event client started()

take departure
  event started
  expect ended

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
