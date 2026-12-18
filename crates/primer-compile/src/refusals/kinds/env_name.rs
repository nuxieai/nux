#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 210;

/// PROPOSED: `env()` given a name that is not one of the four insets.
pub const ENV_NAME: Kind = Kind {
    id: "env.name",
    unit: Unit::Place,
    rule: "`env()` reads one of the four insets of the safe area, the room an edge of the screen keeps clear of the status bar, the home indicator and the sides: `safe-area-inset-top`, `safe-area-inset-right`, `safe-area-inset-bottom` or `safe-area-inset-left`, named inside the parentheses with no quotes of its own.",
    fix: "`env()` takes `safe-area-inset-top`, `safe-area-inset-right`, `safe-area-inset-bottom` or `safe-area-inset-left`.",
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
    column padding-top=\"env(safe-area-top)\"
      text \"Hi\"
"), "env(safe-area-top)", 0, Stage::Checking),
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
    column padding-top=\"env(safe-area-inset-top)\"
      text \"Hi\"
"),
};
