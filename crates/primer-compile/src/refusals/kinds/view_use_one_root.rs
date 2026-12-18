#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 419;

/// PROPOSED: placement (`USE_PLACEMENT`), `id=`, and `transition=` on a use
/// land on the component's sole top-level element; a component whose view has
/// several roots or whose top node is an `if`, `match`, `for`, or use has no
/// single element to take them.
pub const VIEW_USE_ONE_ROOT: Kind = Kind {
    id: "view.use_one_root",
    unit: Unit::Place,
    rule: "Placement, `id`, and `transition` on a use require the component's view to be one element that is always there (not several roots, an `if`, a `match`, a `for`, or a use).",
    fix: "Give the component one root by wrapping its view in one `column`, `row`, or `box`.",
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
      Pair() width=120

component Pair
  view
    text \"First\"
    text \"Second\"
"), "width", 0, Stage::Checking),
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
      Pair() width=120

component Pair
  view
    column
      text \"First\"
      text \"Second\"
"),
};
