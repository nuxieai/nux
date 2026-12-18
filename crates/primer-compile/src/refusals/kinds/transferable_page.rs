#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 320;

/// Raised where the rows of the root's stack are checked, from the
/// components they present.
pub const TRANSFERABLE_PAGE: Kind = Kind {
    id: "transferable.page",
    unit: Unit::Place,
    rule: "A component a row of the stack presents is a page. A page is not carried from one page to another, so it can't be `transferable`.",
    fix: "Remove `transferable` from the page, and mark the component both pages use.",
    wrong: wrong(main!("\
routes nav
  plans \"/\"
  checkout \"/checkout\"

event client plans_opened()

component Shop
  on plans_opened
    start

  action start
    nav = push(nav, path(\"plans\"))

  action show_checkout
    nav = push(nav, path(\"checkout\"))

  action step_back
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == \"plans\"
        Plans(choose=show_checkout)  presentation=\"cover\"
      if e.name == \"checkout\"
        Checkout(close=step_back)  presentation=\"custom\"

component Progress
  state taps = 0

  action tap
    taps = taps + 1

  view
    button press=tap
      text `${taps} taps`

component Plans
  props
    choose: action

  view
    column
      Progress id=\"progress\"
      button id=\"next\" press=choose
        text \"Next\"

component Checkout transferable
  props
    close: action

  view
    column
      Progress id=\"progress\"
      button id=\"back\" press=close
        text \"Back\"
"), "transferable", 0, Stage::Checking),
    right: main!("\
routes nav
  plans \"/\"
  checkout \"/checkout\"

event client plans_opened()

component Shop
  on plans_opened
    start

  action start
    nav = push(nav, path(\"plans\"))

  action show_checkout
    nav = push(nav, path(\"checkout\"))

  action step_back
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == \"plans\"
        Plans(choose=show_checkout)  presentation=\"cover\"
      if e.name == \"checkout\"
        Checkout(close=step_back)  presentation=\"custom\"

component Progress transferable
  state taps = 0

  action tap
    taps = taps + 1

  view
    button press=tap
      text `${taps} taps`

component Plans
  props
    choose: action

  view
    column
      Progress id=\"progress\"
      button id=\"next\" press=choose
        text \"Next\"

component Checkout
  props
    close: action

  view
    column
      Progress id=\"progress\"
      button id=\"back\" press=close
        text \"Back\"
"),
};
