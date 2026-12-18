#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 55;

pub const ID_TWICE: Kind = Kind {
    id: "id.twice",
    unit: Unit::Place,
    rule: "An `id` names one object of a component's scene, so it is written once in a view, across both sides of an `if` too. The same `id` on two components pairs them for Magic Move.",
    fix: "Give each its own id. The same id on two components is a Magic Move pair; inside one view it is a mistake.",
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
    column
      text \"Welcome\" id=\"title\"
      text \"Back\" id=\"title\"
"), "\"title\"", 1, Stage::Checking),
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
    column
      text \"Welcome\" id=\"title\"
      text \"Back\" id=\"subtitle\"
"),
};
