#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 505;

/// `else` on a `parallel` mutation: every send goes out at once, so no single
/// failure settles sequentially.
pub const MUTATION_PARALLEL_ELSE: Kind = Kind {
    id: "mutation.parallel_else",
    unit: Unit::Place,
    rule: "A `parallel` mutation takes no `else`: its sends go out at once in any order. Use the single-flight default, `latest`, or `queue` with `else`.",
    fix: "Remove `else`, or replace `parallel` with the single-flight default, `latest`, or `queue`.",
    wrong: wrong(main!("\
shape Pong
  ok: boolean

send ping(): Pong  needs client

component App
  mutation pong: Pong  parallel  else on_fail
  action on_fail
    exit
"), "else on_fail", 0, Stage::Checking),
    right: main!("\
shape Pong
  ok: boolean

send ping(): Pong  needs client

component App
  mutation pong: Pong  queue  else on_fail
  action on_fail
    exit
"),
};
