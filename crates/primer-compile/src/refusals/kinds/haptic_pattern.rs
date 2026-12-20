#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 488;

/// A `keyframes` `haptic "<name>"` reference that names no declared top-level
/// multi-pulse `haptic` pattern (or names a preset alias instead).
pub const HAPTIC_PATTERN: Kind = Kind {
    id: "haptic.pattern",
    unit: Unit::Place,
    rule: "Inside `keyframes`, `haptic \"<name>\"` must reference a declared top-level multi-pulse `haptic <name>` pattern.",
    fix: "Declare a top-level `haptic <name>` multi-pulse pattern with pulse lines beneath it, or reference an existing pattern.",
    wrong: wrong(
        main!("\
keyframes celebrate
  0ms opacity=0
  300ms opacity=1
  haptic \"coin_burst\"

routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action close
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=close)

component Home
  props
    close: action
  view
    column
      text \"Ready\" animation=\"celebrate\"
      button press=close
        text \"Close\"
"),
        "\"coin_burst\"",
        0,
        Stage::Checking,
    ),
    right: main!("\
haptic coin_burst
  0ms duration=20ms intensity=0.5

keyframes celebrate
  0ms opacity=0
  300ms opacity=1
  haptic \"coin_burst\"

routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action close
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=close)

component Home
  props
    close: action
  view
    column
      text \"Ready\" animation=\"celebrate\"
      button press=close
        text \"Close\"
"),
};
