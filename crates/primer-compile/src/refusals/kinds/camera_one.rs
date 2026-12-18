#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 429;

/// PROPOSED (UNIV-7398): a second `recording-camera` in one recording
/// component.
pub const CAMERA_ONE: Kind = Kind {
    id: "camera.one",
    unit: Unit::Place,
    rule: "A recording has one `recording-camera`. A cut between two views is two `target` keys one frame apart.",
    fix: "Remove this `recording-camera`, and key the first camera's `target` or framing instead.",
    wrong: wrong(main!("\
use recording-device, recording-camera from \"nux/recording\"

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
      recording-device id=\"phone\" take=departure
      recording-camera id=\"cam1\"
      recording-camera id=\"cam2\"
"), "recording-camera", 2, Stage::Checking),
    right: main!("\
use recording-device, recording-camera from \"nux/recording\"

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
      recording-device id=\"phone\" take=departure
      recording-camera id=\"cam1\"
"),
};
