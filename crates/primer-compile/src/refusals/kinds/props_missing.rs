#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 7;
pub(crate) const WRITTEN: &[&str] = &["UseNeedsOne", "UseNeedsMany", "PreviewNeedsOne", "PreviewNeedsMany"];

pub const PROPS_MISSING: Kind = Kind {
    id: "props.missing",
    unit: Unit::Place,
    rule: "A use of a component in a view gives every prop of the component, by name: every prop is supplied exactly once and has no default.",
    fix: "Supply it. Every prop is supplied exactly once and has no default.",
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
      Badge

component Badge
  props
    label: string
  view
    text label
"), "Badge", 0, Stage::Checking),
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
      Badge(label=\"New\")

component Badge
  props
    label: string
  view
    text label
"),
};
