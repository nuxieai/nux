#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 479;

/// A `keyframes` `haptic` pulse line with a missing or invalid `duration=`.
pub const HAPTIC_DURATION: Kind = Kind {
    id: "haptic.duration",
    unit: Unit::Place,
    rule: "Each pulse under `haptic` requires a positive `duration=` time literal between `1ms` and `10000ms`.",
    fix: "Write a duration between `1ms` and `10000ms`, such as `duration=30ms`.",
    wrong: wrong(
        main!("\
routes nav
  home \"/\"

event client started()

keyframes pulse
  55ms opacity=0
  355ms opacity=1
  haptic
    155ms duration=0ms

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
        "0ms",
        0,
        Stage::Checking,
    ),
    right: main!("\
routes nav
  home \"/\"

event client started()

keyframes pulse
  55ms opacity=0
  355ms opacity=1
  haptic
    155ms duration=30ms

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
