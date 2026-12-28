#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 24;
pub(crate) const WRITTEN: &[&str] = &["StackRowNotComponent"];

pub const VIEW_UNKNOWN_TAG: Kind = Kind {
    id: "view.unknown_tag",
    unit: Unit::Place,
    rule: "A view is built from the language's tags, such as `column`, `row`, `box`, `text` and `button`; a name that starts with a capital is a component.",
    fix: "Use one of the language's tags, `column`, `row`, `box`, `stack`, `scroll`, `spacer`, `text`, `image`, `symbol`, `svg`, `video`, `button`, `input`, `toggle`, `slider`, `select`, `option`, `progress` or `overlay`, or the name of a component in reach. A component's name starts with a capital.",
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
      paragraph \"hi\"
"), "paragraph", 0, Stage::Checking),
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
      text \"hi\"
"),
};
