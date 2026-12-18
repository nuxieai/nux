#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 116;

/// An event on an element that does not raise it: `press` on an `input`,
/// `change` or `submit` on any other tag, or a video event on a non-`video` tag.
pub const VIEW_EVENT: Kind = Kind {
    id: "view.event",
    unit: Unit::Place,
    rule: "`press` goes on any element but an `input`. `change` and `submit` go on an `input`. `ended`, `pause`, `playing`, `timeupdate` and `durationchange` go on a `video`.",
    fix: "Run the action with `press` on a `button`, move `change=` and `submit=` to an `input`, or move video events to a `video`.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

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
    button change=close
      text \"Close\"
"), "change", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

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
    button press=close
      text \"Close\"
"),
};
