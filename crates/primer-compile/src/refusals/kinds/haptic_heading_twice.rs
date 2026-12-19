#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 476;

/// Two bare `haptic` headings inside one `keyframes` block.
pub const HAPTIC_HEADING_TWICE: Kind = Kind {
    id: "haptic.heading_twice",
    unit: Unit::Place,
    rule: "A `keyframes` block holds at most one `haptic` track.",
    fix: "Combine all haptic pulses under the single `haptic` heading.",
    wrong: wrong(
        main!("\
routes nav
  home \"/\"

event client started()

keyframes pulse
  0ms opacity=0
  300ms opacity=1
  haptic
    0ms duration=20ms
  haptic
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
        "haptic",
        1,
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
    0ms duration=20ms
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
