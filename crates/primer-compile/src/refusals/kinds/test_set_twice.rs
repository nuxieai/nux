#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 344;

/// A second line of the same kind before a test's first step, or at the
/// top of a test file: `size`, `text-size`, or a `prefer` of the same
/// name. Refused at the second line's word (UNIV-6980).
pub const TEST_SET_TWICE: Kind = Kind {
    id: "test.set_twice",
    unit: Unit::Place,
    rule: "Before a test's first step, each of `size`, `text-size` and a `prefer` of one name is written once.",
    fix: "Keep one of the two lines, or move the second after a step, where it is a change.",
    wrong: wrong_in(tested!(settings_base!(), "\
test \"it opens\"
  size 390x844
  size 1024x768
  event started
  expect route home
"), "main.test", "size", 1, Stage::Checking),
    right: tested!(settings_base!(), "\
test \"it opens\"
  size 390x844
  event started
  size 1024x768
  expect route home
"),
};
