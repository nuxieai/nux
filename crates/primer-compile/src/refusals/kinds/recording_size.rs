#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 414;

/// PROPOSED (UNIV-7398): a recording component's root element is missing a
/// written `width` or `height`, or one of them is not a whole, even number
/// of points.
pub const RECORDING_SIZE: Kind = Kind {
    id: "recording.size",
    unit: Unit::Place,
    rule: "A recording component's root element has a written `width` and `height`, each a whole, even number of points.",
    fix: "Give the recording's root element a written even `width` and `height` in points, such as `width=360 height=640`, which exports at three times that size.",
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
    column width=1921 height=1080 animation=\"launch\"
      recording-device id=\"phone\" take=departure
"), "width=1921", 0, Stage::Checking),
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
