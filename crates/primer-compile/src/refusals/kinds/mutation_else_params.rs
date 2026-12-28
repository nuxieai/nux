#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 504;

/// A mutation's `else` action declares more than one parameter or a parameter
/// whose type is not `Failure`.
pub const MUTATION_ELSE_PARAMS: Kind = Kind {
    id: "mutation.else_params",
    unit: Unit::Place,
    rule: "A mutation's `else` names a root action taking 0 parameters or 1 parameter of type `Failure`.",
    fix: "Declare the action with 0 parameters or 1 parameter of type `Failure`.",
    wrong: wrong(main!("\
shape Pong
  ok: boolean

send ping(): Pong  needs client

component App
  state failed_msg = \"\"
  mutation pong: Pong  else on_fail
  action on_fail(msg: string)
    failed_msg = msg
"), "on_fail", 0, Stage::Checking),
    right: main!("\
shape Pong
  ok: boolean

send ping(): Pong  needs client

component App
  state failed_msg = \"\"
  mutation pong: Pong  else on_fail
  action on_fail(err: Failure)
    failed_msg = err.message
"),
};
