#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 209;

/// PROPOSED: a `box-shadow` that is not one outer shadow or `none`.
pub const STYLE_SHADOW: Kind = Kind {
    id: "style.shadow",
    unit: Unit::Place,
    rule: "`box-shadow` takes one outer shadow in quotes (horizontal and vertical offset, optional blur and spread in points, and a color: hex, a theme token or `light-dark()`), or `\"none\"`.",
    fix: "Write one outer shadow in quotes, such as `box-shadow=\"0 4 12 #00000040\"`, or `box-shadow=\"none\"`.",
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
    column box-shadow=\"0 4 12 rgba(0, 0, 0, 0.25)\"
      text \"Hi\"
"), "rgba(0, 0, 0, 0.25)", 0, Stage::Checking),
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
    column box-shadow=\"0 4 12 #00000040\"
      text \"Hi\"
"),
};
