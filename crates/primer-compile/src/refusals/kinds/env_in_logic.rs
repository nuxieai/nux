#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 211;

/// PROPOSED: `env()`, `calc()` or a length in `rem` read by logic, not written as a length of the look.
pub const ENV_IN_LOGIC: Kind = Kind {
    id: "env.in_logic",
    unit: Unit::Place,
    rule: "`env()`, `calc()` and a length in `rem` give a length of the look, worked out where the view is drawn: each is the whole of a length's quoted value in a style or on a tag, and logic, a derive, a condition or a value in parentheses, cannot read one.",
    fix: "`env()`, `calc()` and a length in `rem` are lengths of the look. Write one in quotes where a length goes, in a style or on a tag.",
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
    column padding-top=(env(safe-area-inset-top) + 16)
      text \"Hi\"
"), "env(safe-area-inset-top)", 0, Stage::Checking),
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
    column padding-top=\"calc(env(safe-area-inset-top) + 16)\"
      text \"Hi\"
"),
};
