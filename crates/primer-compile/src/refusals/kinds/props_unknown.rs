#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 8;
pub(crate) const WRITTEN: &[&str] = &["PreviewState"];

pub const PROPS_UNKNOWN: Kind = Kind {
    id: "props.unknown",
    unit: Unit::Place,
    rule: "Where a component is used it is given only the props it declares in `props`, each by its declared name.",
    fix: "Remove it, or give a prop the component declares in its place.",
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
      Home(close=leave, open=leave)

component Home
  props
    close: action
"), "open", 0, Stage::Checking),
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
"),
};
