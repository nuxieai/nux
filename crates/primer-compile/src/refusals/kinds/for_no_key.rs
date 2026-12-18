#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 289;

/// A `for` in a view gives its rows a `key`. The machine keeps
/// a row's instance by its key while the list changes, so a row keeps its
/// state wherever its item moves.
pub const FOR_NO_KEY: Kind = Kind {
    id: "for.no_key",
    unit: Unit::Place,
    rule: "A `for` in a view has a `key`: a value read from the item that is different for every row, by which a row keeps its state when the list changes.",
    fix: "Add `key=` with a value that is different for every row.",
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
      for name in [\"Yearly\", \"Monthly\"]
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
