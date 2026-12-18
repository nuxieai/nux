#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 345;
pub(crate) const READER: bool = true;

/// Every kind, so a tool can list them and a test can check each is
/// earned.
pub const KEYFRAMES_FRAME: Kind = Kind {
    id: "keyframes.frame",
    unit: Unit::Place,
    rule: "A frame of a `keyframes` block starts with when it is, `from`, `to`, a percent from `0%` to `100%` or a time such as `100ms` or `1.2s`, then the values it keys, each `name=value`.",
    fix: "Start the frame with `from`, `to`, a percent such as `50%` or a time such as `100ms`, and key at least one value after it.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

keyframes breathe
  half opacity=0.4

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
      text \"Saving…\" animation=\"breathe 1.6s ease-in-out infinite\"
      button press=close
        text \"Close\"
"), "half", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

keyframes breathe
  50% opacity=0.4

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
      text \"Saving…\" animation=\"breathe 1.6s ease-in-out infinite\"
      button press=close
        text \"Close\"
"),
};
