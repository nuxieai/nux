#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 102;

/// PROPOSED: no document has an id for lines beneath a use of a component
/// that are not its props. A component takes no content from where it is
/// used: what differs between two uses is a prop.
pub const VIEW_USE_CONTENT: Kind = Kind {
    id: "view.use_content",
    unit: Unit::Place,
    rule: "A component takes no content from where it is used: the lines beneath a use, and what follows its name, are its props, and what differs between two uses is handed in as a prop.",
    fix: "Declare a prop for what differs in the component, hand it in where the component is used, and show it in the component's own view.",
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
        text \"Today\"

component Badge
  props
    label: string
  view
    text label
"), "text \"Today\"", 0, Stage::Checking),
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
      Badge(label=\"Today\")

component Badge
  props
    label: string
  view
    text label
"),
};
