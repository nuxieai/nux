#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 430;

/// PROPOSED (UNIV-7398): a second `recording-export` in one recording
/// component.
pub const EXPORT_ONE: Kind = Kind {
    id: "export.one",
    unit: Unit::Place,
    rule: "A recording has one `recording-export`, holding its frame rate, poster time and mark.",
    fix: "Keep one `recording-export`, move any setting you want into the first one, and remove this one.",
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
      recording-export fps=60
      recording-export fps=30
"), "recording-export", 2, Stage::Checking),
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
