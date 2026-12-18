#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 141;

/// PROPOSED: a style whose `from` leads back to itself.
pub const STYLE_FROM_ITSELF: Kind = Kind {
    id: "style.from_itself",
    unit: Unit::Place,
    rule: "A style starts from another with `from`, and never from itself, however many styles the chain passes through.",
    fix: "Start it from a style that does not start from it, or leave out `from`.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

style Card from Card
  padding=16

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
"), "Card", 1, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

style Card
  padding=16 background-color=#151c1f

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
