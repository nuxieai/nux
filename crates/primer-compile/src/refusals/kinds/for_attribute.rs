#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 297;

/// PROPOSED: no document has an id for an attribute on a `for` line other
/// than its key. How the rows sit is the holding element's, and how each
/// looks is the row's component's.
pub const FOR_ATTRIBUTE: Kind = Kind {
    id: "for.attribute",
    unit: Unit::Place,
    rule: "A `for` line takes `key=` and nothing else: how the rows look is set on the element that holds the `for` and in the row's component.",
    fix: "Remove it, and set it on the element that holds the `for` or in the row's component.",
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
      for name in [\"Yearly\", \"Monthly\"] key=name gap=12
        Badge(label=name)

component Badge
  props
    label: string
  view
    text label
"), "gap", 0, Stage::Checking),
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
    column gap=12
      for name in [\"Yearly\", \"Monthly\"] key=name
        Badge(label=name)

component Badge
  props
    label: string
  view
    text label
"),
};
