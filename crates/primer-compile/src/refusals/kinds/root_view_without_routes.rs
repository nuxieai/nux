#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 5;

pub const ROOT_VIEW_WITHOUT_ROUTES: Kind = Kind {
    id: "root.view_without_routes",
    unit: Unit::Place,
    rule: "The root's `view` draws the stack, so a root with a `view` has `routes` at the top of its file.",
    fix: "Add `routes` with a row for each component the view shows.",
    wrong: wrong(main!("\
event client started()

component App
  on started
    close
  action close
    exit
  view
    for e in stack(nav) key=e.id
      Paywall(close=close)

component Paywall
  props
    close: action
  view
    button id=\"close\" press=close
      text \"Close\"
"), "view\n    for e in stack(nav) key=e.id\n      Paywall(close=close)", 0, Stage::Checking),
    right: main!("\
routes nav
  paywall \"/paywall\"

event client started()

component App
  on started
    close
  action close
    exit
  view
    for e in stack(nav) key=e.id
      Paywall(close=close)

component Paywall
  props
    close: action
  view
    button id=\"close\" press=close
      text \"Close\"
"),
};
