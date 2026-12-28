#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 87;

/// A mutation's `then` action declares >1 parameter or 1 parameter whose type
/// differs from the mutation's declared shape.
pub const MUTATION_THEN_PARAMS: Kind = Kind {
    id: "mutation.then_params",
    unit: Unit::Place,
    rule: "A mutation's `then` names a root action taking 0 parameters or 1 parameter of the mutation's answer shape.",
    fix: "Declare the action with 0 parameters or 1 parameter matching the mutation's shape.",
    wrong: wrong(main!("\
shape Pong
  ok: boolean

send ping(): Pong  needs client

component App
  state good = false
  mutation pong: Pong  then done
  action done(ok: boolean)
    good = ok
"), "done", 0, Stage::Checking),
    right: main!("\
shape Pong
  ok: boolean

send ping(): Pong  needs client

component App
  state good = false
  mutation pong: Pong  then done
  action done(res: Pong)
    good = res.ok
"),
};
