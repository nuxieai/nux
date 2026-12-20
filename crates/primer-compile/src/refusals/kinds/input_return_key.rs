#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 486;

/// An `input`'s `return-key` worked out, not one of the quoted return keys.
pub const INPUT_RETURN_KEY: Kind = Kind {
    id: "input.return_key",
    unit: Unit::Place,
    rule: "An `input`'s `return-key` is fixed when the plan is made: one of `\"default\"`, `\"done\"`, `\"next\"`, `\"go\"`, `\"search\"`, `\"send\"` and `\"continue\"`, written out in quotes.",
    fix: "Write one of the return keys in quotes, such as `return-key=\"done\"`.",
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
  state action_key = \"done\"
  action keep(text: string)
    email = text
  view
    column
      input id=\"email\" value=email change=keep label=\"Email\" return-key=action_key
"), "action_key", 1, Stage::Checking),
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
      input id=\"email\" value=email change=keep label=\"Email\" return-key=\"done\"
"),
};
