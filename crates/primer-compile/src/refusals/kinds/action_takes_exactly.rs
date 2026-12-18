#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 178;

/// PROPOSED: an action handed to an action prop that takes an `option<T>` where
/// the prop gives a `T`. A plan hands an action exactly the types it
/// takes.
pub const ACTION_TAKES_EXACTLY: Kind = Kind {
    id: "action.takes_exactly",
    unit: Unit::Place,
    rule: "An action handed to an `action` prop takes exactly the types the prop gives, a `T` as a `T` and not as an `option<T>`.",
    fix: "Declare the values it takes with the types the prop gives.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action chosen(n: option<number>)
    exit
  view
    for e in stack(nav) key=e.id
      Home(pick=chosen)

component Home
  props
    pick: action(number)
  view
    button id=\"one\" press=pick(1)
      text \"One\"
"), "chosen", 1, Stage::Writing),
    right: main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action chosen(n: number)
    exit
  view
    for e in stack(nav) key=e.id
      Home(pick=chosen)

component Home
  props
    pick: action(number)
  view
    button id=\"one\" press=pick(1)
      text \"One\"
"),
};
