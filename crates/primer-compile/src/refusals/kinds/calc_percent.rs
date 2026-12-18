#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 207;

/// PROPOSED: a percent inside `calc()`.
pub const CALC_PERCENT: Kind = Kind {
    id: "calc.percent",
    unit: Unit::Place,
    rule: "`calc()` works out a length from numbers of points, lengths in `rem` and the insets `env()` gives, with `+` and `-` between lengths and `*` or `/` by a number. A percent is a share of the parent, known only as the view is laid out, so it is written on its own.",
    fix: "A share of the parent cannot be used inside `calc()`. Write the percentage on its own, or use points.",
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
    column padding-top=\"calc(env(safe-area-inset-top) + 10%)\"
      text \"Hi\"
"), "10%", 0, Stage::Checking),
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
