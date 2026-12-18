#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 436;

/// PROPOSED (UNIV-7398): a key on a device's `time` or an audio's
/// `current-time`, other than the heading's last key for it, with no
/// `animation-timing-function=` written in its frame.
pub const RECORDING_TIME_CURVE: Kind = Kind {
    id: "recording.time_curve",
    unit: Unit::Place,
    rule: "Every key on a device's `time` or an audio's `current-time`, except the heading's last key for it, writes an `animation-timing-function=` curve so it does not silently ease.",
    fix: "Write `animation-timing-function=\"linear\"` on this frame.",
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
  \"phone\"
    0s time=0s
    3s time=3s

component Launch
  view
    column width=360 height=640 animation=\"launch\"
      recording-device id=\"phone\" take=departure
"), "time=0s", 0, Stage::Checking),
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
  \"phone\"
    0s time=0s animation-timing-function=\"linear\"
    3s time=3s

component Launch
  view
    column width=360 height=640 animation=\"launch\"
      recording-device id=\"phone\" take=departure
"),
};
