#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 266;
pub(crate) const WRITTEN: &[&str] = &["SettingNotTestFile"];

/// PROPOSED (UNIV-6820): a test written anywhere but at the top of a test
/// file: inside a component, or at the top of a file that is not a test
/// file. Refused once for each test; the reader reads its block, so
/// nothing else is refused because of it.
pub const TEST_FILE: Kind = Kind {
    id: "test.file",
    unit: Unit::Place,
    rule: "A test is written at the top of a test file: a file of the Experience whose name ends in `.test.pr`, such as `main.test.pr`. No test is written inside a component or in any other file.",
    fix: "Move the test to `main.test.pr`, beside `main.pr`, at the top of the file. It needs no `use`: a test finds every name as `main.pr` does.",
    wrong: wrong(main!("\
event client started()

component App
  on started
    finish
  action finish
    exit
  test \"starting ends it\"
    event started
    expect ended
"), "test \"starting ends it\"", 0, Stage::Checking),
    right: tested!("\
event client started()

component App
  on started
    finish
  action finish
    exit
", "\
test \"starting ends it\"
  event started
  expect ended
"),
};
