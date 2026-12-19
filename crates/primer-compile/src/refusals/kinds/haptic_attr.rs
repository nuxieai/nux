#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 480;

/// An unknown attribute written on a `keyframes` `haptic` pulse line.
pub const HAPTIC_ATTR: Kind = Kind {
    id: "haptic.attr",
    unit: Unit::Place,
    rule: "A pulse line under `haptic` takes only `duration=` and optional `intensity=`.",
    fix: "Remove the unsupported attribute and keep only `duration=` and optional `intensity=`.",
    wrong: wrong(
        main!("\
routes nav
  home \"/\"

event client started()

keyframes pulse
  0ms opacity=0
  300ms opacity=1
  haptic
    100ms duration=30ms sharpness=0.5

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
      text \"Welcome\" animation=\"pulse\"
      button press=close
        text \"Close\"
"),
        "sharpness",
        0,
        Stage::Checking,
    ),
    right: main!("\
routes nav
  home \"/\"

event client started()

keyframes pulse
  0ms opacity=0
  300ms opacity=1
  haptic
    100ms duration=30ms intensity=0.5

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
      text \"Welcome\" animation=\"pulse\"
      button press=close
        text \"Close\"
"),
};
