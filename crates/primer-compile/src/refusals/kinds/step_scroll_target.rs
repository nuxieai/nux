#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 426;

/// `scroll "<id>" by <x> <y>` targeting an element that is not a
/// `scroll`.
pub const STEP_SCROLL_TARGET: Kind = Kind {
    id: "step.scroll_target",
    unit: Unit::Place,
    rule: "`scroll \"<id>\" by <x> <y>` scrolls a `scroll` element.",
    fix: "Target a `scroll` element's `id`, or change the element's tag to `scroll`.",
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
      box id=\"feed\"
        text \"Item\"
      button id=\"close\" press=close
        text \"Close\"

take scrolling
  event started
  scroll \"feed\" by 0 -120
  tap \"close\"
  expect ended
"), "\"feed\"", 1, Stage::Checking),
    right: main!("\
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
      scroll id=\"feed\" height=240
        text \"Item\"
      button id=\"close\" press=close
        text \"Close\"

take scrolling
  event started
  scroll \"feed\" by 0 -120
  tap \"close\"
  expect ended
"),
};
