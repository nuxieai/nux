#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 417;

/// PROPOSED (UNIV-7398): a recording component used inside another
/// component's view or in a `preview`.
pub const RECORDING_USED: Kind = Kind {
    id: "recording.used",
    unit: Unit::Place,
    rule: "A recording component never ships and cannot be used in another component's view or in a `preview`.",
    fix: "Remove this use of the recording component, or remove every `nux/recording` tag from it if it should ship.",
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
      Launch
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
"), "Launch", 0, Stage::Checking),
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
