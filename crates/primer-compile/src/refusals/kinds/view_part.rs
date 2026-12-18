#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 127;
pub(crate) const WRITTEN: &[&str] = &["PartGenerated", "PartSelection"];

/// A part under an element other than an `input`'s `::placeholder`: Nux draws no generated box and style parts (`:disabled`, `:checked`, `:active`) go in a `style`.
pub const VIEW_PART: Kind = Kind {
    id: "view.part",
    unit: Unit::Place,
    rule: "Nux draws no generated box: an element's one `::` part is an `input`'s `::placeholder`, and `:disabled`, `:checked` and `:active` go in a `style`.",
    fix: "Write `::placeholder` under an `input`, or move `:disabled`, `:checked` or `:active` into a `style`.",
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
  action rename(text: string)
    name = text
  view
    column
      input id=\"name\" value=name change=rename label=\"Name\" placeholder=\"Your name\"
      text \"Hello\"
        ::before
          color=#8e8e93
"), "::before", 0, Stage::Checking),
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
  action rename(text: string)
    name = text
  view
    column
      input id=\"name\" value=name change=rename label=\"Name\" placeholder=\"Your name\"
      text \"Hello\"
"),
};
