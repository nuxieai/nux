#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 128;

/// A `maxlength` that is not a whole number from 1 to 16383 written out: the field's limit is fixed when the plan is made.
pub const MAXLENGTH_VALUE: Kind = Kind {
    id: "maxlength.value",
    unit: Unit::Place,
    rule: "`maxlength` is a whole number from 1 to 16383, written out.",
    fix: "Write the number, such as `maxlength=20`.",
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
  state name = \"\"
  state sent = false
  action rename(text: string)
    name = text
  action send
    sent = true
  view
    column
      input id=\"name\" value=name change=rename label=\"Username\" maxlength=99999
"), "99999", 0, Stage::Checking),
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
  state name = \"\"
  state sent = false
  action rename(text: string)
    name = text
  action send
    sent = true
  view
    column
      input id=\"name\" value=name change=rename label=\"Username\" maxlength=20
"),
};
