#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 484;

/// An `input`'s `autofocus` was not a literal `true` or `false`.
pub const INPUT_AUTOFOCUS: Kind = Kind {
    id: "input.autofocus",
    unit: Unit::Place,
    rule: "An `input`'s `autofocus` is fixed when the plan is made: write `autofocus=true` or `autofocus=false`.",
    fix: "Write `autofocus=true` or `autofocus=false`.",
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
  state email = \"\"
  state focus_now = true
  action keep(text: string)
    email = text
  view
    column
      input id=\"email\" value=email change=keep label=\"Email\" autofocus=focus_now
"), "focus_now", 1, Stage::Checking),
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
  state email = \"\"
  action keep(text: string)
    email = text
  view
    column
      input id=\"email\" value=email change=keep label=\"Email\" autofocus=true
"),
};
