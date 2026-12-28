#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 7;
pub(crate) const WRITTEN: &[&str] = &["UseNeedsOne", "UseNeedsMany", "PreviewNeedsOne", "PreviewNeedsMany"];

pub const PROPS_MISSING: Kind = Kind {
    id: "props.missing",
    unit: Unit::Place,
    rule: "A use of a component gives every required prop (those without `= default` or `option<T>`), by `name=value` or shorthand `name`.",
    fix: "Supply each required prop by `name=value` or shorthand `name`, or declare a default.",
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
