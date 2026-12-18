#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 199;
pub(crate) const READER: bool = true;
pub(crate) const WRITTEN: &[&str] = &["MatchInView"];

/// PROPOSED: a `match` where a view takes an element whose cases give
/// values.
pub const VIEW_MATCH: Kind = Kind {
    id: "view.match",
    unit: Unit::Place,
    rule: "A `match` in a view shows an element in each case, `case none => text \"Calm\"`. A value chosen there is a choice in the element, `(note == none ? \"Calm\" : \"Busy\")`, or a `derive` that holds it.",
    fix: "Show the value in the element as a choice, such as `text (note == none ? \"Calm\" : \"Busy\")`; or choose it in a `derive` and show its name in the element.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state note: option<string> = none
  view
    text id=\"feeling\"
      match note
        case none => \"Calm\"
        case some(note) => \"Busy\"
"), "case none => \"Calm\"", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state note: option<string> = none
  derive feeling = match note { case none => \"Calm\", case some(note) => \"Busy\" }
  view
    text feeling id=\"feeling\"
"),
};
