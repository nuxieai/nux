#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 433;
pub(crate) const WRITTEN: &[&str] = &["CameraNeeds3dWritten", "CameraNeeds3dKeyed"];

/// PROPOSED (UNIV-7398): a `recording-camera` writes or keys a 3D setting
/// (`yaw`, `pitch`, `focal-length`, `aperture` or `focus`) in a recording with
/// no `recording-device` whose `look` is `"3d"`.
pub const CAMERA_NEEDS_3D: Kind = Kind {
    id: "camera.needs_3d",
    unit: Unit::Place,
    rule: "A `recording-camera`'s 3D settings (`yaw`, `pitch`, `focal-length`, `aperture` and `focus`) need at least one `recording-device` with `look=\"3d\"`.",
    fix: "Give a `recording-device` `look=\"3d\"` (or leave `look` out, since `\"3d\"` is the default), or remove the 3D camera setting.",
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
      recording-device id=\"phone\" take=departure look=\"flat\"
      recording-camera id=\"camera\" yaw=15
"), "yaw=15", 0, Stage::Checking),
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
      recording-device id=\"phone\" take=departure look=\"3d\"
      recording-camera id=\"camera\" yaw=15
"),
};
