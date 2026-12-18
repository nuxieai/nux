#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 180;

/// PROPOSED: an action one run of which, on some path through its lines
/// and the lines of the actions it runs in place, makes more of something
/// than the machine takes in one run: a second call of an action prop (a
/// component's action calls one action prop each run), or more requests
/// (64), sends (256) or routes presented at
/// once (32) than the machine's limits. No document states these for
/// authors; they are the machine's rules over one run.
pub const ACTION_PER_RUN: Kind = Kind {
    id: "action.per_run",
    unit: Unit::Place,
    rule: "One run of an action calls at most one `action` prop, on any path through its lines and the actions it runs in place; a second is called from an action of its own.",
    fix: "Call the second action prop from an action of its own.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

component App
  state n = 0
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action bump
    n = n + 1
  view
    for e in stack(nav) key=e.id
      Card(first=bump, second=bump)

component Card
  props
    first: action
    second: action
  action press
    first
    second
"), "second", 2, Stage::Writing),
    right: main!("\
routes nav
  home \"/\"

event client started()

component App
  state n = 0
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action bump
    n = n + 1
  view
    for e in stack(nav) key=e.id
      Card(first=bump, second=bump)

component Card
  props
    first: action
    second: action
  action press
    first
  action press_again
    second
"),
};
