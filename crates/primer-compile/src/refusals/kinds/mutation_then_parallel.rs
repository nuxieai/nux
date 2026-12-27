#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 86;

/// PROPOSED: `then` on a `parallel` mutation: every send goes out at once,
/// so no one answer is the one after which an action runs.
pub const MUTATION_THEN_PARALLEL: Kind = Kind {
    id: "mutation.then_parallel",
    unit: Unit::Place,
    rule: "A `parallel` mutation takes no `then`: its sends go out at once and land in any order. A mutation with `then` is written with nothing, so the newest send wins, or with `queue`, so each waits its turn.",
    fix: "Remove `then`, or write `queue` in place of `parallel`.",
    wrong: wrong(main!("\
shape Pong
  ok: boolean

send ping(): Pong  needs device

component App
  mutation pong: Pong  parallel  then done
  action done
    exit
"), "then done", 0, Stage::Checking),
    right: main!("\
shape Pong
  ok: boolean

send ping(): Pong  needs device

component App
  mutation pong: Pong  queue  then done
  action done
    exit
"),
};
