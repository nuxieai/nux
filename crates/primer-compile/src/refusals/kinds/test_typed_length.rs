#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 133;

/// A `type` step whose text is longer than the field takes: the phone would cut it and the test would not.
pub const TEST_TYPED_LENGTH: Kind = Kind {
    id: "test.typed_length",
    unit: Unit::Place,
    rule: "A `type` step types what the field takes: at most its `maxlength` UTF-16 code units.",
    fix: "Shorten the text, or raise the `input`'s `maxlength`.",
    wrong: wrong_in(tested!("\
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
      input id=\"name\" value=name change=rename label=\"Username\" maxlength=8
", "\
test \"the name is typed\"
  event started
  type \"name\" \"adalovelace\"
"), "main.test", "\"adalovelace\"", 0, Stage::Checking),
    right: tested!("\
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
      input id=\"name\" value=name change=rename label=\"Username\" maxlength=12
", "\
test \"the name is typed\"
  event started
  type \"name\" \"adalovelace\"
"),
};
