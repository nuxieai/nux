#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 483;

/// A `keyframes` block with a `haptic` track referenced by an unsupported Phase 1 playback mode (`scroll-timeline=`, `-primer-drag-timeline=`, `animation-timeline="-primer-presentation"`, or `-primer-exit-animation=`).
pub const HAPTIC_UNSUPPORTED_MODE: Kind = Kind {
    id: "haptic.unsupported_mode",
    unit: Unit::Place,
    rule: "A `keyframes` block with a `haptic` track can only be played via `animation=`, `-primer-enter-animation=`, or an `animator` state (not `-primer-exit-animation=` or a scroll, drag, or presentation `animation-timeline=`).",
    fix: "Play the haptic `keyframes` block with `animation=`, `-primer-enter-animation=`, or an `animator` state, or remove its `haptic` track.",
    wrong: wrong(
        main!("\
routes nav
  home \"/\"

event client started()

keyframes fade_out
  0ms opacity=1
  200ms opacity=0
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
  state shown = true
  action hide
    shown = false
  view
    column
      if shown
        text \"Welcome\" -primer-exit-animation=\"fade_out\"
      button press=hide
        text \"Hide\"
      button press=close
        text \"Close\"
"),
        "\"fade_out\"",
        0,
        Stage::Checking,
    ),
    right: main!("\
routes nav
  home \"/\"

event client started()

keyframes fade_out
  0ms opacity=1
  200ms opacity=0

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
  state shown = true
  action hide
    shown = false
  view
    column
      if shown
        text \"Welcome\" -primer-exit-animation=\"fade_out\"
      button press=hide
        text \"Hide\"
      button press=close
        text \"Close\"
"),
};
