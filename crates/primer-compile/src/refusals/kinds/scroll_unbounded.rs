#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 299;

/// PROPOSED: no document has an id for a `scroll` with no height of its
/// own. It is as tall as what it holds, so it never scrolls. Raised as the
/// plan is written, where the `scroll`'s look is worked out with its
/// style and the element it is in is known.
pub const SCROLL_UNBOUNDED: Kind = Kind {
    id: "scroll.unbounded",
    unit: Unit::Place,
    rule: "A `scroll` scrolls what is taller than the `scroll` itself, so its own height comes from outside it: a `height`, a `max-height`, `flex` in a `column` that has a height, or a `column` with a height that it sits directly in. A height reaches it only through elements that each have one: a `column` in between needs a `height`, or `flex=1` with `min-height=0`.",
    fix: "Give the `scroll` its height: `height=\"100%\"` when it is the root element of a component, `flex=1` when it shares a `column` that has a height, or a length such as `height=320`, and on a `column` in between, `flex=1 min-height=0`.",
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
    scroll
      column padding=24
        text \"Terms of use\"
"), "scroll", 0, Stage::Writing),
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
      column padding=24
        text \"Terms of use\"
"),
};
