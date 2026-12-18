#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 129;

/// An `input`'s `type` worked out, not one of the seven kinds written out:
/// the keyboard is chosen when the plan is made.
pub const INPUT_TYPE: Kind = Kind {
    id: "input.type",
    unit: Unit::Place,
    rule: "An `input`'s `type` is fixed when the plan is made: one of `\"text\"`, `\"email\"`, `\"password\"`, `\"search\"`, `\"tel\"`, `\"url\"` and `\"number\"`, written out in quotes.",
    fix: "Write one of the seven, such as `type=\"email\"`. With no `type`, an `input` is `\"text\"`.",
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
  state keyboard = \"email\"
  action keep(text: string)
    email = text
  view
    column
      input id=\"email\" value=email change=keep label=\"Email\" type=keyboard
"), "keyboard", 1, Stage::Checking),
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
      input id=\"email\" value=email change=keep label=\"Email\" type=\"email\"
"),
};
