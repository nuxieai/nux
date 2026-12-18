#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 341;
pub(crate) const READER: bool = true;

/// A `size` line of a test, or at the top of a test file, that is not two
/// whole numbers above zero with `x` between them (UNIV-6980).
pub const TEST_SIZE: Kind = Kind {
    id: "test.size",
    unit: Unit::Place,
    rule: "`size` gives a width and a height in whole points, written `size 390x844`.",
    fix: "Write the two numbers with an `x` between them.",
    wrong: wrong_in(tested!(settings_base!(), "\
test \"it opens\"
  size 390 844
  event started
  expect route home
"), "main.test", "390 844", 0, Stage::Checking),
    right: tested!(settings_base!(), "\
test \"it opens\"
  size 390x844
  event started
  expect route home
"),
};
