#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 343;
pub(crate) const READER: bool = true;

/// A `text-size` line that is not a number of points above zero
/// (UNIV-6980).
pub const TEST_TEXT_SIZE: Kind = Kind {
    id: "test.text_size",
    unit: Unit::Place,
    rule: "`text-size` gives the person's body text size as a number of points above zero: `text-size 23`.",
    fix: "Write the size as a number.",
    wrong: wrong_in(tested!(settings_base!(), "\
test \"it opens\"
  text-size large
  event started
  expect route home
"), "main.test", "large", 0, Stage::Checking),
    right: tested!(settings_base!(), "\
test \"it opens\"
  text-size 23
  event started
  expect route home
"),
};
