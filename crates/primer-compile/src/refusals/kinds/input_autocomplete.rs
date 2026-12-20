#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 485;

/// An `input`'s `autocomplete` worked out, not one of the quoted autofill hints.
pub const INPUT_AUTOCOMPLETE: Kind = Kind {
    id: "input.autocomplete",
    unit: Unit::Place,
    rule: "An `input`'s `autocomplete` is fixed when the plan is made: one of `\"off\"`, `\"one-time-code\"`, `\"tel\"`, `\"email\"`, `\"name\"`, `\"given-name\"`, `\"family-name\"`, `\"username\"`, `\"new-password\"`, `\"current-password\"` and `\"postal-code\"`, written out in quotes.",
    fix: "Write one of the autofill hints in quotes, such as `autocomplete=\"one-time-code\"`.",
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
  state code = \"\"
  state hint = \"one-time-code\"
  action keep(text: string)
    code = text
  view
    column
      input id=\"code\" value=code change=keep label=\"Code\" autocomplete=hint
"), "hint", 1, Stage::Checking),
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
  state code = \"\"
  action keep(text: string)
    code = text
  view
    column
      input id=\"code\" value=code change=keep label=\"Code\" autocomplete=\"one-time-code\"
"),
};
