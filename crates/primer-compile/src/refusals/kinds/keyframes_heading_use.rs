#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 352;
pub(crate) const WRITTEN: &[&str] = &["HeadingUse"];

/// A heading that names an element of another component: one a use
/// draws, the use itself, or every row of a `for`.
pub const KEYFRAMES_HEADING_USE: Kind = Kind {
    id: "keyframes.heading_use",
    unit: Unit::Place,
    rule: "A heading names an element this component draws. A use of a component, and each row of a `for`, draws its own elements, so a block that moves them plays inside that component.",
    fix: "Play the block inside that component, with `animation=` on an element of its own view.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

keyframes arrive
  \"price\"
    0ms opacity=0
    300ms opacity=1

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
    column animation=\"arrive\"
      Price()
      button press=close
        text \"Close\"

component Price
  view
    text \"$4.99\" id=\"price\"
"), "\"arrive\"", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

keyframes arrive
  \"price\"
    0ms opacity=0
    300ms opacity=1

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
      Price()
      button press=close
        text \"Close\"

component Price
  view
    text \"$4.99\" id=\"price\" animation=\"arrive\"
"),
};
