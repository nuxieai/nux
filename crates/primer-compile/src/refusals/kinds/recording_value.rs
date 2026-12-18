#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 437;
pub(crate) const WRITTEN: &[&str] = &["RecordingValueFraction", "RecordingValuePositive", "RecordingValueNonnegative"];

/// PROPOSED (UNIV-7398): a recording tag attribute written or keyed outside
/// its valid numeric range (0 to 1 for shares, above 0 for positive numbers,
/// 0 or above for nonnegative numbers).
pub const RECORDING_VALUE: Kind = Kind {
    id: "recording.value",
    unit: Unit::Place,
    rule: "Recording attributes stay in range: `opacity`, `volume`, `target-framing` and `target-strength` from `0` to `1`; `scale`, `zoom`, `focal-length` and `playback-rate` above `0`; `aperture` `0` or above.",
    fix: "Write a number within the attribute's valid range.",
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
    column width=360 height=640 animation=\"launch\"
      recording-device id=\"phone\" take=departure opacity=1.5
"), "1.5", 0, Stage::Checking),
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
    column width=360 height=640 animation=\"launch\"
      recording-device id=\"phone\" take=departure opacity=0.5
"),
};
