#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 428;
pub(crate) const WRITTEN: &[&str] = &["KeyframesTagAttribute", "KeyframesTagNoKeyable"];

/// PROPOSED (UNIV-7398): a `keyframes` frame under a heading naming a host-read
/// library tag keys an attribute that is not marked `keyable` on that tag or
/// that the tag does not declare.
pub const KEYFRAMES_TAG_ATTRIBUTE: Kind = Kind {
    id: "keyframes.tag_attribute",
    unit: Unit::Place,
    rule: "Under a heading that names a library tag, a frame keys only the attributes that tag marks keyable.",
    fix: "Key one of the tag's keyable attributes, and write any other setting on the tag itself.",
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
    0s look=\"flat\"
    2s rotate-y=0

component Launch
  view
    column width=360 height=640 animation=\"launch\"
      recording-device id=\"phone\" take=departure
"), "look", 0, Stage::Checking),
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
    0s rotate-y=-18
    2s rotate-y=0

component Launch
  view
    column width=360 height=640 animation=\"launch\"
      recording-device id=\"phone\" take=departure
"),
};
