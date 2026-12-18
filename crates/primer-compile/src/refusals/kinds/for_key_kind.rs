#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 290;

/// PROPOSED: no document has an id for a `for`'s key of a kind the machine
/// does not compare exactly. It keys rows by a number, a boolean, a
/// `string`, an enum value, a duration or a moment, and a key that is
/// `none` is a fault when it runs, so an optional key is refused here.
pub const FOR_KEY_KIND: Kind = Kind {
    id: "for.key_kind",
    unit: Unit::Place,
    rule: "A `for`'s key is a number, a boolean, a string, an enum value, a duration or a moment: a value that is compared exactly, and never `none`.",
    fix: "Give `key=` a field of the item that is one of those and is different for every row, such as its id.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

shape Plan
  id: string
  name: string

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
      for plan in [Plan(id=\"yearly\", name=\"Yearly\"), Plan(id=\"monthly\", name=\"Monthly\")] key=plan
        Badge(label=plan.name)

component Badge
  props
    label: string
  view
    text label
"), "plan", 1, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

shape Plan
  id: string
  name: string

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
      for plan in [Plan(id=\"yearly\", name=\"Yearly\"), Plan(id=\"monthly\", name=\"Monthly\")] key=plan.id
        Badge(label=plan.name)

component Badge
  props
    label: string
  view
    text label
"),
};
