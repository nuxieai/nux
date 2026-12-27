#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 88;

/// PROPOSED: a `mutation` in a component other than the root. Sends are
/// made by the root's actions, and the answers they hold live in the
/// root's record.
pub const MUTATION_NOT_ROOT: Kind = Kind {
    id: "mutation.not_root",
    unit: Unit::Place,
    rule: "A `mutation` is declared in the root, whose actions send into it. A component the root shows reads what it holds through a prop the root hands it: `busy=pending(bought)`.",
    fix: "Move the mutation to the root, and hand a component what it needs of it as a prop.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

shape Pong
  ok: boolean

send ping(): Pong  needs client

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  mutation pong: Pong
"), "mutation pong: Pong", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

shape Pong
  ok: boolean

send ping(): Pong  needs client

component App
  mutation pong: Pong
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
"),
};
