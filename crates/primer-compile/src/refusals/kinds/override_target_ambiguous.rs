#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 527;

pub const OVERRIDE_TARGET_AMBIGUOUS: Kind = Kind {
    id: "override.target_ambiguous",
    unit: Unit::Place,
    rule: "An `override \"<path>\"` must resolve to one unique element inside the component, never an element repeated inside a `for` loop or matched more than once.",
    fix: "Target an element outside a `for` loop, or pass a prop to customize repeated rows.",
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

component Row
  props
    label: string
  view
    text label id=\"item\"

component List
  view
    column
      for label in [\"One\", \"Two\"] key=label
        Row(label=label) id=\"row\"

component Home
  view
    List
      override \"row.item\"
        color=#16A34A
"), "\"row.item\"", 0, Stage::Checking),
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

component Row
  props
    label: string
  view
    text label id=\"item\"

component List
  view
    column
      Row(label=\"One\") id=\"row\"

component Home
  view
    List
      override \"row.item\"
        color=#16A34A
"),
};
