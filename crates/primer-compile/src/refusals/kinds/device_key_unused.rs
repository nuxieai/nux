#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 435;
pub(crate) const WRITTEN: &[&str] = &["DeviceKeyUnusedWritten", "DeviceKeyUnusedKeyed"];

/// PROPOSED (UNIV-7398): a `recording-device` with `look="flat"` writes or
/// keys `rotate-x`, `rotate-y` or `translate-z`, or one with `look="none"`
/// writes or keys an attribute other than `translate-x`, `translate-y`,
/// `scale`, `opacity` and `time`.
pub const DEVICE_KEY_UNUSED: Kind = Kind {
    id: "device.key_unused",
    unit: Unit::Place,
    rule: "A `recording-device` with `look=\"flat\"` ignores `rotate-x`, `rotate-y` and `translate-z`; one with `look=\"none\"` uses only `translate-x`, `translate-y`, `scale`, `opacity` and `time`.",
    fix: "Use `look=\"3d\"` on the `recording-device`, or remove the unused attribute or keys.",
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
    0s rotate-y=-18
    2s rotate-y=0

component Launch
  view
    column width=360 height=640 animation=\"launch\"
      recording-device id=\"phone\" take=departure look=\"flat\"
"), "rotate-y=-18", 0, Stage::Checking),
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
      recording-device id=\"phone\" take=departure look=\"3d\"
"),
};
