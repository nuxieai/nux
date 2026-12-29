#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 532;

pub const OVERRIDE_DYNAMIC_CONTENT: Kind = Kind {
    id: "override.dynamic_content",
    unit: Unit::Place,
    rule: "A content override (`text`, `image`, or `symbol`) takes a static literal and only replaces static content—never content already driven by a prop or expression.",
    fix: "Pass a value to the component's prop instead of overriding its content.",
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
  props
    title: string
  view
    text title id=\"title\"

component Home
  view
    Card(title=\"Annual\")
      override \"title\"
        text \"Best value\"
"), "text \"Best value\"", 0, Stage::Checking),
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
  props
    title: string
  view
    text title id=\"title\"

component Home
  view
    Card(title=\"Best value\")
"),
};
