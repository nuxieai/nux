#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 431;

/// PROPOSED (UNIV-7398): a `recording-export`'s `fps` attribute set to
/// something other than 30 or 60.
pub const EXPORT_FPS: Kind = Kind {
    id: "export.fps",
    unit: Unit::Place,
    rule: "A recording exports at 30 or 60 frames a second.",
    fix: "Write `fps=30` or `fps=60`, or leave `fps` out for 60.",
    wrong: wrong(main!("\
use recording-device, recording-export from \"nux/recording\"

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
      recording-export fps=24
"), "24", 0, Stage::Checking),
    right: main!("\
use recording-device, recording-export from \"nux/recording\"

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
      recording-export fps=60
"),
};
