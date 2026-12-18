#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 104;

pub const PIN_OUTSIDE_STACK: Kind = Kind {
    id: "pin.outside_stack",
    unit: Unit::Place,
    rule: "A pin, `top`, `right`, `bottom` or `left`, places a child of a `stack` that floats over the stack's first child, at the stack's edges. An element or a use whose parent is not a `stack` is laid out by its parent, and is not pinned.",
    fix: "Put the element in a `stack`, or place it with what its parent lays out by: `margin`, `align-self`, and the parent's `gap`, `justify-content` and `align-items`.",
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
    column
      text \"New\" top=8
      button press=close
        text \"Close\"
"), "top", 0, Stage::Checking),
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
    stack
      button press=close
        text \"Close\"
      text \"New\" top=8
"),
};
