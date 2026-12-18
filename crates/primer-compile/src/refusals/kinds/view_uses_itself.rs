#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 105;

/// PROPOSED: no document has an id for a component that uses itself. A use
/// is an instance made with the instance that holds it, so one that holds
/// itself, straight or through another, would be made without end.
pub const VIEW_USES_ITSELF: Kind = Kind {
    id: "view.uses_itself",
    unit: Unit::Place,
    rule: "A use is an instance made with the instance whose view holds it, so a component is never used inside itself, straight or through another component, and the root, whose view lists the stack, is used in no view.",
    fix: "Use a component that does not hold this one here, or build this part of the view from elements.",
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
      Badge(label=\"New\")

component Badge
  props
    label: string
  view
    column
      text label
      Badge(label=label)
"), "Badge", 2, Stage::Checking),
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
      Badge(label=\"New\")

component Badge
  props
    label: string
  view
    column
      text label
"),
};
