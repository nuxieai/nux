#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 87;

/// PROPOSED: a mutation's `then` action that takes values. It runs with
/// nothing, and reads the mutation.
pub const MUTATION_THEN_PARAMS: Kind = Kind {
    id: "mutation.then_params",
    unit: Unit::Place,
    rule: "A mutation's `then` names an action of the root that takes nothing: it runs once each time an answer lands, and reads the answer from the mutation by its name.",
    fix: "Declare the action with no values, and read the answer from the mutation in it.",
    wrong: wrong(main!("\
shape Pong
  ok: boolean

send ping(): Pong  needs device

component App
  state good = false
  mutation pong: Pong  then done
  action done(ok: boolean)
    good = ok
"), "done", 0, Stage::Checking),
    right: main!("\
shape Pong
  ok: boolean

send ping(): Pong  needs device

component App
  state good = false
  mutation pong: Pong  then done
  action done
    good = match pong { case some(pong) => pong.ok, case none => false }
"),
};
