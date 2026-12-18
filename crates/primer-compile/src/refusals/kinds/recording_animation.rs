#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 415;
pub(crate) const WRITTEN: &[&str] = &["RecordingAnimationInner"];

/// PROPOSED (UNIV-7398): a recording component's root element plays no timed
/// `keyframes` block, or writes a duration, delay, repeat, direction, fill
/// or `animation-timeline=` on its `animation=`.
pub const RECORDING_ANIMATION: Kind = Kind {
    id: "recording.animation",
    unit: Unit::Place,
    rule: "A recording component's root element plays one timed `keyframes` block from start to finish, with no duration, delay, repeat, direction or fill written.",
    fix: "Write `animation=\"<name>\"` alone on the recording's root element, naming a `keyframes` block written in times (`0s`, `3s`).",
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
    column width=1920 height=1080 animation=\"launch 4s\"
      recording-device id=\"phone\" take=departure
"), "\"launch 4s\"", 0, Stage::Checking),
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
