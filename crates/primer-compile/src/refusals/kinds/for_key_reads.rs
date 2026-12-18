#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 291;

/// PROPOSED: no document has an id for a `for`'s key that reads more than
/// its item. The machine works a row's key out from the item and values
/// written out alone, so the same item keeps the same row; a key that read
/// the index, a prop or a state would give an item a new row as the list
/// or the state changes.
pub const FOR_KEY_READS: Kind = Kind {
    id: "for.key_reads",
    unit: Unit::Place,
    rule: "A `for`'s key reads only the item and values written out: the same item gives the same key, whatever the component's state is and wherever the item stands in the list.",
    fix: "Read the key from the item alone, such as `key=plan.id`.",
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
      for name, index in [\"Yearly\", \"Monthly\"] key=index
        Badge(label=name)

component Badge
  props
    label: string
  view
    text label
"), "index", 1, Stage::Checking),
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
      for name, index in [\"Yearly\", \"Monthly\"] key=name
        Badge(label=name)

component Badge
  props
    label: string
  view
    text label
"),
};
