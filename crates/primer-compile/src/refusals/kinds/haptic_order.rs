#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 481;

/// Duplicate or out-of-order timestamps in a `keyframes` `haptic` track.
pub const HAPTIC_ORDER: Kind = Kind {
    id: "haptic.order",
    unit: Unit::Place,
    rule: "Pulses under `haptic` must appear in strictly increasing timestamp order.",
    fix: "Sort pulses from earliest to latest with distinct timestamps.",
    wrong: wrong(
        main!("\
routes nav
  home \"/\"

event client started()

keyframes pulse
  0ms opacity=0
  300ms opacity=1
  haptic
    200ms duration=20ms
    100ms duration=20ms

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
        "100ms",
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
    100ms duration=20ms
    200ms duration=20ms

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
