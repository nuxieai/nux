#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 138;
pub(crate) const WRITTEN: &[&str] = &["LookTakes", "WeightWord", "QuotedNumber"];

/// PROPOSED: a value a style property does not take.
pub const STYLE_VALUE: Kind = Kind {
    id: "style.value",
    unit: Unit::Place,
    rule: "Each style property takes its own kind of value. A number is bare: points such as `24`, a weight such as `700`; so is a hex color. Anything else is quoted: a percent, a length in `rem`, `env()` or `calc()`, such as `\"50%\"`, a token of the `theme`, `\"ink\"`, one of its words, `\"center\"`, or several parts, `padding=\"24 16\"`. A size is at least 0; a margin and `letter-spacing` go below it.",
    fix: "Write a value the property takes: `24` for `24px`, 0 or more for a size, a color as a token of the theme in quotes or `#` and hex digits, or one of the property's words in quotes.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

style Card
  padding=16 gap=-8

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
    column class=Card
      button press=close
        text \"Close\"
"), "-8", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

style Card
  padding=16 gap=8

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
    column class=Card
      button press=close
        text \"Close\"
"),
};
