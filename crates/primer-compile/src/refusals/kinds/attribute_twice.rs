#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 151;

/// PROPOSED: no document has an id for an attribute, `id` or `press`
/// written twice on one element, or an attribute that gives an element's
/// content again (`text "a" text="b"`). An object has one value for each
/// key (UNIV-6445).
pub const ATTRIBUTE_TWICE: Kind = Kind {
    id: "attribute.twice",
    unit: Unit::Place,
    rule: "An element, and a `style`, takes each attribute, `id` and event once, and an element's content (what follows `text`) is its `text` given once.",
    fix: "Keep one.",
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
    box width=\"50%\" width=\"40%\"
"), "width", 1, Stage::Checking),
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
    box width=\"50%\"
"),
};
