#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 418;
pub(crate) const WRITTEN: &[&str] = &["TakeUnknown"];

/// PROPOSED (UNIV-7398): a `take=` attribute whose bare name matches no
/// `take` declared anywhere in the Experience's non-test files.
pub const TAKE_UNKNOWN: Kind = Kind {
    id: "take.unknown",
    unit: Unit::Place,
    rule: "A `take=` attribute names a `take` declared at the top of a non-test `.pr` file of the Experience.",
    fix: "Name an existing `take` without quotes, or declare `take <name>` at the top of a `.pr` file.",
    wrong: wrong(main!("\
use recording-device from \"nux/recording\"

event client started()

component App
  on started
    finish
  action finish
    exit

take departure
  event started
  expect ended

keyframes launch
  0s opacity=1
  3s opacity=1

component Launch
  view
    column width=1920 height=1080 animation=\"launch\"
      recording-device id=\"phone\" take=departre
"), "departre", 0, Stage::Checking),
    right: main!("\
use recording-device from \"nux/recording\"

event client started()

component App
  on started
    finish
  action finish
    exit

take departure
  event started
  expect ended

keyframes launch
  0s opacity=1
  3s opacity=1

component Launch
  view
    column width=1920 height=1080 animation=\"launch\"
      recording-device id=\"phone\" take=departure
"),
};
