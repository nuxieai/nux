#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 205;

/// PROPOSED: `color-scheme` given a value worked out, not `"light"` or
/// `"dark"` written out.
pub const COLOR_SCHEME_VALUE: Kind = Kind {
    id: "color_scheme.value",
    unit: Unit::Place,
    rule: "`color-scheme=\"dark\"` or `color-scheme=\"light\"` on an element fixes the scheme for it and everything in it; without it an element follows what surrounds it. The scheme is fixed when the plan is made, so it takes one of those two words, written out in quotes.",
    fix: "Write `color-scheme=\"light\"` or `color-scheme=\"dark\"`.",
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
  state shade = \"dark\"
  view
    column color-scheme=shade
      text \"Hi\" color=\"light-dark(#16211d, #eef3f1)\"
"), "shade", 1, Stage::Checking),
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
    column color-scheme=\"dark\"
      text \"Hi\" color=\"light-dark(#16211d, #eef3f1)\"
"),
};
