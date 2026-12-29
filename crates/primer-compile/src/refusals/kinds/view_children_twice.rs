#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 521;

pub const VIEW_CHILDREN_TWICE: Kind = Kind {
    id: "view.children_twice",
    unit: Unit::Place,
    rule: "Each named slot (`children <name>`) may appear at most once per rendered branch of a component view.",
    fix: "Remove the second `children <name>` placement, or place the two inside mutually exclusive `if`/`else` or `match` branches.",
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

component Card
  slot leading
  view
    row
      children leading
      children leading

component Home
  view
    Card
"), "children leading", 1, Stage::Checking),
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

component Card
  slot leading
  view
    row
      children leading

component Home
  view
    Card
"),
};
