#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 150;

/// PROPOSED: no document has an id for a side of a view's `if` that is not
/// one element. A plan's region shows and hides one object for each side,
/// so each side holds one element (UNIV-6445).
pub const VIEW_IF_ONE_ELEMENT: Kind = Kind {
    id: "view.if_one_element",
    unit: Unit::Place,
    rule: "Each side of an `if` and each case of a `match` in a view is one element: what a side or a case shows together sits inside one `column`, `row` or `box`.",
    fix: "Put what each side or case shows inside one element, such as a `column` or a `box`.",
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
  state shown = false
  view
    if shown
      text \"Open\"
      text \"Now\"
"), "\
if shown
      text \"Open\"
      text \"Now\"", 0, Stage::Checking),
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
  state shown = false
  view
    if shown
      column
        text \"Open\"
        text \"Now\"
"),
};
