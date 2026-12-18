#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 294;

/// PROPOSED: no document has an id for a `for` a `stack` holds. The rows
/// of a `for` follow one another in the element that holds it, and the
/// children of a `stack` lie over one another (UNIV-6989).
pub const FOR_IN_STACK: Kind = Kind {
    id: "for.in_stack",
    unit: Unit::Place,
    rule: "A `for` sits in a `column`, a `row` or a `box`: the rows of a `for` follow one another, and the children of a `stack` lie over one another. This is the `stack` element; the entries of a router are `stack(nav)`, listed in the root's view.",
    fix: "Put the `for` in a `column` or a `row` inside the `stack`.",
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
    stack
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
    stack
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
