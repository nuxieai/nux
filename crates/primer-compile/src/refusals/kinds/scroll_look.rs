#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 300;

/// PROPOSED: no document has an id for a property of a flex box's layout
/// on a `scroll`. A `scroll` is a block, so it would compile and do
/// nothing. Raised as the plan is written, beside `scroll.unbounded`.
pub const SCROLL_LOOK: Kind = Kind {
    id: "scroll.look",
    unit: Unit::Place,
    rule: "A `scroll` stacks what it holds from the top. `gap`, `flex-direction`, `flex-wrap`, `justify-content`, `align-items` and `align-content` belong to a `column` or a `row`.",
    fix: "Put one `column` inside the `scroll` and write the property on the `column`.",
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
    scroll height=\"100%\" gap=12
      text \"Terms of use\"
      text \"Privacy\"
"), "gap=12", 0, Stage::Writing),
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
    scroll height=\"100%\"
      column gap=12
        text \"Terms of use\"
        text \"Privacy\"
"),
};
