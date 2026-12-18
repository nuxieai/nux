#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 434;
pub(crate) const WRITTEN: &[&str] = &["CameraTargetDeviceNamed", "CameraTargetDeviceUnnamed"];

/// PROPOSED (UNIV-7398): a `recording-camera` sets or keys a non-`none`
/// `target` in a recording with two or more devices and no `target-device=`.
pub const CAMERA_TARGET_DEVICE: Kind = Kind {
    id: "camera.target_device",
    unit: Unit::Place,
    rule: "In a recording with two or more devices, a `recording-camera` with a `target` names which device with `target-device=`.",
    fix: "Add `target-device=\"<id>\"` on `recording-camera`, naming the `recording-device` to frame.",
    wrong: wrong(main!("\
use recording-device, recording-camera from \"nux/recording\"

routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    column
      text \"Welcome\" id=\"title\"
      button id=\"close\" press=close
        text \"Close\"

take departure
  event started
  tap \"close\"
  expect ended

keyframes launch
  0s opacity=1
  3s opacity=1

component Launch
  view
    column width=360 height=640 animation=\"launch\"
      recording-device id=\"phone\" take=departure
      recording-device id=\"tablet\" take=departure
      recording-camera id=\"camera\" target=\"title\"
"), "target=\"title\"", 0, Stage::Checking),
    right: main!("\
use recording-device, recording-camera from \"nux/recording\"

routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    column
      text \"Welcome\" id=\"title\"
      button id=\"close\" press=close
        text \"Close\"

take departure
  event started
  tap \"close\"
  expect ended

keyframes launch
  0s opacity=1
  3s opacity=1

component Launch
  view
    column width=360 height=640 animation=\"launch\"
      recording-device id=\"phone\" take=departure
      recording-device id=\"tablet\" take=departure
      recording-camera id=\"camera\" target=\"title\" target-device=\"phone\"
"),
};
