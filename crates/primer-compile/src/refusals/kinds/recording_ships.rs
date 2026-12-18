#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 416;
pub(crate) const WRITTEN: &[&str] = &["RecordingShipsRoute", "RecordingShipsStray"];

/// PROPOSED (UNIV-7398): a `nux/recording` tag written in a component that
/// ships with the Experience (the root, a route-presented component, or a
/// component without a `recording-device`).
pub const RECORDING_SHIPS: Kind = Kind {
    id: "recording.ships",
    unit: Unit::Place,
    rule: "A recording never ships with the Experience: the root component, any route-presented component, and any shipped component cannot write `nux/recording` tags.",
    fix: "Move the recording into its own component that no route or shipped view uses.",
    wrong: wrong(main!("\
use recording-device from \"nux/recording\"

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
      recording-device id=\"phone\" take=departure
      button id=\"close\" press=close
        text \"Close\"

take departure
  event started
  tap \"close\"
  expect ended
"), "recording-device", 1, Stage::Checking),
    right: main!("\
use recording-device from \"nux/recording\"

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
    column width=1920 height=1080 animation=\"launch\"
      recording-device id=\"phone\" take=departure
"),
};
