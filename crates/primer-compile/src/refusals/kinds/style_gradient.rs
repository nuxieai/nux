#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 208;

/// PROPOSED: a `background-image` that is not one gradient written out,
/// or a gradient the engine draws no CSS reading of.
pub const STYLE_GRADIENT: Kind = Kind {
    id: "style.gradient",
    unit: Unit::Place,
    rule: "`background-image` takes one `linear-gradient(..)` or `radial-gradient(..)` in quotes, drawn over `background-color` inside `border-radius`. A linear one takes an angle or `to` a side or a corner; a radial one `circle` or `ellipse`, a size and `at` a center. Each stop is a hex color, a theme token or `light-dark()`, with up to two percents.",
    fix: "Write one gradient in quotes, such as `background-image=\"linear-gradient(90deg, #ff8a00, #e52e71)\"`: each stop a color with a percent or none, a clear color as `#` and eight hex digits, and one color alone as `background-color`.",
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
    column background-image=\"linear-gradient(180deg, #ff8a00, transparent)\"
      text \"Hi\"
"), "transparent", 0, Stage::Checking),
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
    column background-image=\"linear-gradient(180deg, #ff8a00, #ff8a0000)\"
      text \"Hi\"
"),
};
