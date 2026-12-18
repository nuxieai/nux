#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 293;

/// PROPOSED: no document has an id for a `for` that no element holds. A
/// plan's `for` is a region of the element that holds it, and its rows sit
/// in that element; at the top of a view, or as a side of an `if`, it has
/// none (UNIV-6981).
pub const FOR_OUTSIDE_ELEMENT: Kind = Kind {
    id: "for.outside_element",
    unit: Unit::Place,
    rule: "A `for` stands inside an element, which its rows sit in: it is not the top of a view, not a side of an `if`, and not a case of a `match`.",
    fix: "Put the `for` inside a `column`, a `row` or a `box`.",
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
    for name in [\"Yearly\", \"Monthly\"] key=name
      Badge(label=name)

component Badge
  props
    label: string
  view
    text label
"), "for", 1, Stage::Checking),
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
    column
      for name in [\"Yearly\", \"Monthly\"] key=name
        Badge(label=name)

component Badge
  props
    label: string
  view
    text label
"),
};
