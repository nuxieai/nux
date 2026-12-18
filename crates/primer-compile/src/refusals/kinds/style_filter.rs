#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 470;

/// A `filter` or `backdrop-filter` value that is not a valid CSS filter chain or `none`.
pub const STYLE_FILTER: Kind = Kind {
    id: "style.filter",
    unit: Unit::Place,
    rule: "`filter` takes `\"none\"` or space-separated CSS filter functions (`blur(<=64px)`, `drop-shadow(x y [blur] color)`, `brightness`, `contrast`, `saturate`, `grayscale`, `hue-rotate`, `sepia`, `invert`); `backdrop-filter` takes `\"none\"` or `blur(<=64px)`, `saturate`, `brightness`, and `contrast`.",
    fix: "Write valid CSS filter functions in quotes, such as `filter=\"blur(8px) brightness(1.05)\"` or `backdrop-filter=\"blur(20px) saturate(180%)\"`, or `\"none\"`.",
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
    column backdrop-filter=\"blur(96px)\"
      text \"Hi\"
"), "96px", 0, Stage::Checking),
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
    column backdrop-filter=\"blur(20px) saturate(180%)\"
      text \"Hi\"
"),
};
