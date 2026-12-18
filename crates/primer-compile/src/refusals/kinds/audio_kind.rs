#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 432;

const AUDIO_KIND_ASSETS: &[crate::Asset<'static>] = &[
    crate::Asset { path: "assets/voice.flac", kind: crate::AssetKind::Other, bytes: 1024 },
    crate::Asset { path: "assets/voice.m4a", kind: crate::AssetKind::Other, bytes: 1024 },
];

/// PROPOSED (UNIV-7398): a `recording-audio` whose `file=` is not an `.m4a`,
/// `.mp3`, `.wav` or `.ogg` file.
pub const AUDIO_KIND: Kind = Kind {
    id: "audio.kind",
    unit: Unit::Place,
    rule: "A `recording-audio` plays an `.m4a`, `.mp3`, `.wav` or `.ogg` file.",
    fix: "Name an `.m4a`, `.mp3`, `.wav` or `.ogg` file in the folder.",
    wrong: wrong_with(main!("\
use recording-device, recording-audio from \"nux/recording\"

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
      recording-audio id=\"voice\" file=\"assets/voice.flac\"
"), AUDIO_KIND_ASSETS, "\"assets/voice.flac\"", 0, Stage::Checking),
    right: main!("\
use recording-device, recording-audio from \"nux/recording\"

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
      recording-audio id=\"voice\" file=\"assets/voice.m4a\"
"),
};
