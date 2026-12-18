#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 158;
pub(crate) const WRITTEN: &[&str] = &["OptionalActionProp"];

/// An action prop held in an option, `option<action>`, or an action prop
/// read as a value. A plan's action prop is always given
/// an action, and is only run.
pub const PROP_OPTIONAL_ACTION: Kind = Kind {
    id: "prop.optional_action",
    unit: Unit::Place,
    rule: "An `action` prop is always given an action, never `none`, so its type is never an option, and it is only run: where nothing should happen, it is handed an action that does nothing, and a `boolean` prop beside it may say whether there is one.",
    fix: "Make it `action`, and hand it an action that does nothing where there is none.",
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
    close: option<action>
"), "option<action>", 0, Stage::Checking),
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
