#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 478;

/// A `haptic` heading inside a `keyframes` block with no pulse lines beneath it.
pub const HAPTIC_EMPTY: Kind = Kind {
    id: "haptic.empty",
    unit: Unit::Place,
    rule: "A `haptic` heading inside a `keyframes` block must contain at least one pulse line beneath it.",
    fix: "Add at least one pulse line (such as `0ms duration=20ms intensity=0.5`) beneath `haptic`, or remove the empty heading.",
    wrong: wrong(
        main!("\
routes nav
  home \"/\"

event client started()

keyframes pulse
  0ms opacity=0
  300ms opacity=1
  haptic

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
    0ms duration=20ms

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
