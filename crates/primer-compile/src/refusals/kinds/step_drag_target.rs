#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 425;

/// `drag "<id>" by <x> <y>` targeting an element that neither declares
/// `-primer-drag-timeline=` nor accepts pointer drags natively (`scene3d`,
/// `canvas`, or `model3d` with `orbit` enabled).
pub const STEP_DRAG_TARGET: Kind = Kind {
    id: "step.drag_target",
    unit: Unit::Place,
    rule: "`drag \"<id>\" by <x> <y>` drags an element with `-primer-drag-timeline=`, a `scene3d`, a `canvas`, or a `model3d` with `orbit=\"drag\"` (or `orbit=true`).",
    fix: "Add swipe handlers and `-primer-drag-timeline=\"--name x\"` to the element, enable `orbit=\"drag\"` on a `model3d`, target a `scene3d` or `canvas`, or remove the `drag` step.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home(close=exit)

component Home
  props
    close: action
  view
    column
      box id=\"card\"
        text \"Offer\"
      button id=\"close\" press=close
        text \"Close\"

take dragging
  event started
  drag \"card\" by 120 0
  tap \"close\"
  expect ended
"), "\"card\"", 1, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

keyframes fade
  0% opacity=0.2
  100% opacity=1

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home(close=exit)

component Home
  props
    close: action
  view
    column
      box id=\"backdrop\" animation=\"fade linear\" animation-timeline=\"--drag\" animation-range=\"0 160\"
        text \"Behind\"
      box id=\"card\" swiperight=close -primer-drag-timeline=\"--drag x\"
        text \"Offer\"
      button id=\"close\" press=close
        text \"Close\"

take dragging
  event started
  drag \"card\" by 120 0
  tap \"close\"
  expect ended
"),
};
