#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 342;
pub(crate) const READER: bool = true;

/// A `prefer` line that names anything but `prefers-color-scheme` (`dark` or
/// `light`) or `prefers-reduced-motion` (`reduce` or `no-preference`).
pub const TEST_PREFER: Kind = Kind {
    id: "test.prefer",
    unit: Unit::Place,
    rule: "`prefer` names what the device prefers and its value: `prefer prefers-color-scheme dark` (or `light`), or `prefer prefers-reduced-motion reduce` (or `no-preference`).",
    fix: "Write `prefers-color-scheme` with `dark` or `light`, or `prefers-reduced-motion` with `reduce` or `no-preference`.",
    wrong: wrong_in(tested!(settings_base!(), "\
test \"it opens\"
  prefer dark
  event started
  expect route home
"), "main.test", "dark", 0, Stage::Checking),
    right: tested!(settings_base!(), "\
test \"it opens\"
  prefer prefers-color-scheme dark
  event started
  expect route home
"),
};
