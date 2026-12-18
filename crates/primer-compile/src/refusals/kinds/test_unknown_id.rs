#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 56;
pub(crate) const WRITTEN: &[&str] = &["UnknownId"];

pub const TEST_UNKNOWN_ID: Kind = Kind {
    id: "test.unknown_id",
    unit: Unit::Place,
    rule: "A test's `tap`, `expect text`, `expect has` and `expect missing` name an `id` given to an element of a component a row of the stack shows.",
    fix: "Put that `id` on the element, or correct the name.",
    wrong: wrong_in(tested!("\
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
    button id=\"close\" press=close
      text \"Close\"
", "\
test \"it closes\"
  event started
  tap \"shut\"
"), "main.test", "\"shut\"", 0, Stage::Checking),
    right: tested!("\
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
    button id=\"close\" press=close
      text \"Close\"
", "\
test \"it closes\"
  event started
  tap \"close\"
"),
};
