#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 126;

/// A `class=` choice on an `input` where one style has a `::placeholder` and the other has none, whose text color there is worked out as the view runs: the placeholder takes that side's text color at a third, which the compiler writes only when it is written out.
pub const PLACEHOLDER_CHOSEN: Kind = Kind {
    id: "placeholder.chosen",
    unit: Unit::Place,
    rule: "When `class=` on an `input` chooses between a style with a `::placeholder` and one without, the one without shows its text color at a third, so its text color is written out, not worked out as the view runs.",
    fix: "Give that style a `::placeholder`.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

style Sent
  ::placeholder
    color=#8e8e93

style Plain
  padding=4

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
  view
    column color=(sent ? \"#1d1d1f\" : \"#3a3a3c\")
      input id=\"name\" value=name change=rename label=\"Name\" placeholder=\"Your name\" class=(sent ? Sent : Plain)
"), "class=(sent ? Sent : Plain)", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

style Sent
  ::placeholder
    color=#8e8e93

style Plain
  padding=4
  ::placeholder
    color=#aeaeb2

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
  view
    column color=(sent ? \"#1d1d1f\" : \"#3a3a3c\")
      input id=\"name\" value=name change=rename label=\"Name\" placeholder=\"Your name\" class=(sent ? Sent : Plain)
"),
};
