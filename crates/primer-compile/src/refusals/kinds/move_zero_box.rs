#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 318;

/// Raised as the plan is written, where the pairs a `move` row flies are
/// found ([`crate::emit::moves`]).
pub const MOVE_ZERO_BOX: Kind = Kind {
    id: "move.zero_box",
    unit: Unit::Place,
    rule: "A text or an icon with an `id` a `move` row flies scales its own box, so its box can't be zero: no `width`, `height`, `max-width`, `max-height` or `font-size` of 0.",
    fix: "Remove the zero size, or remove the `id` so it fades with its page instead of flying.",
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
        Checkout(close=step_back)  presentation=\"move\"

component Plans
  props
    choose: action

  view
    column
      button id=\"plan\" press=choose
        text \"Yearly\" id=\"name\"

component Checkout
  props
    close: action

  view
    column
      text \"Yearly\" id=\"name\" height=0
      button press=close
        text \"Back\"
"), "0", 0, Stage::Writing),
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
        Checkout(close=step_back)  presentation=\"move\"

component Plans
  props
    choose: action

  view
    column
      button id=\"plan\" press=choose
        text \"Yearly\" id=\"name\"

component Checkout
  props
    close: action

  view
    column
      text \"Yearly\" id=\"name\"
      button press=close
        text \"Back\"
"),
};
