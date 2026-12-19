#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 477;

/// An attribute written on a `keyframes` `haptic` heading line.
pub const HAPTIC_HEADING_ATTR: Kind = Kind {
    id: "haptic.heading_attr",
    unit: Unit::Place,
    rule: "The `haptic` heading inside a `keyframes` block takes no attributes on its line.",
    fix: "Remove attributes from the `haptic` heading line and write `duration=` and `intensity=` on each pulse line beneath it.",
    wrong: wrong(
        main!("\
routes nav
  home \"/\"

event client started()

keyframes pulse
  0ms opacity=0
  300ms opacity=1
  haptic from=100ms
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
        "from",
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
