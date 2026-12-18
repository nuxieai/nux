#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 145;

/// PROPOSED: two properties of one element that set the same value, one
/// of them worked out as the view runs.
pub const STYLE_TWO_WRITERS: Kind = Kind {
    id: "style.two_writers",
    unit: Unit::Place,
    rule: "Each value of an element's look is set by one property when either is worked out as the view runs: `flex` and `flex-grow` both set how much spare room the element takes, so they are not both written then. Written out, the later wins.",
    fix: "Set each part once: write the parts apart (`flex-grow`, `flex-shrink`, `flex-basis`), or write both values out.",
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
  state roomy = false
  view
    column
      box flex=(roomy ? 2 : 1) flex-grow=4
        button press=close
          text \"Close\"
"), "flex-grow=4", 0, Stage::Writing),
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
  state roomy = false
  view
    column
      box flex-grow=(roomy ? 2 : 1)
        button press=close
          text \"Close\"
"),
};
