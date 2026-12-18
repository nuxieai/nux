#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 268;

/// PROPOSED (UNIV-6820): a `use` of a test file, which gives nothing to
/// another file. Known by the path's ending, whether or not the file is
/// handed in.
pub const USE_TEST_FILE: Kind = Kind {
    id: "use.test_file",
    unit: Unit::Place,
    rule: "A test file gives nothing to another file: `use` brings names in from a file that declares them.",
    fix: "Name the file that declares it: `use Offer from \"main\"`.",
    wrong: wrong(&[File { path: "main.pr", text: "\
use Mood from \"main.test\"

event client started()

component App
  state mood = Mood(name=\"calm\")
  on started
    finish
  action finish
    exit
" }, File { path: "moods.pr", text: "\
shape Mood
  name: string
" }, File { path: "main.test.pr", text: "\
test \"starting ends it\"
  event started
  expect ended
" }], "\"main.test\"", 0, Stage::Checking),
    right: &[File { path: "main.pr", text: "\
use Mood from \"moods\"

event client started()

component App
  state mood = Mood(name=\"calm\")
  on started
    finish
  action finish
    exit
" }, File { path: "moods.pr", text: "\
shape Mood
  name: string
" }, File { path: "main.test.pr", text: "\
test \"starting ends it\"
  event started
  expect ended
" }],
};
