#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 319;
pub(crate) const READER: bool = true;

/// Raised by the reader, on the line of a use.
pub const TRANSFERABLE_ON_USE: Kind = Kind {
    id: "transferable.on_use",
    unit: Unit::Place,
    rule: "`transferable` marks a component where it is defined, after its name: `component Progress transferable`. A use carries no mark.",
    fix: "Remove `transferable` from the use and write it after the component's name where it is defined.",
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
      Progress transferable id=\"progress\"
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
