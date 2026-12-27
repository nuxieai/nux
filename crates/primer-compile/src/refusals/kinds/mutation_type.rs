#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 85;

/// PROPOSED: a send into a mutation of another type, or of a send with no
/// answer type, or a mutation whose type is not a shape.
pub const MUTATION_TYPE: Kind = Kind {
    id: "mutation.type",
    unit: Unit::Place,
    rule: "A `mutation` holds the answer of the sends made into it: its type is the shape a `send` declares as its answer, and only sends with that answer type are sent into it.",
    fix: "Send into a mutation of the send's answer type, or declare one: `mutation name: Answer`.",
    wrong: wrong(main!("\
shape Pong
  ok: boolean

shape Other
  ok: boolean

send ping(): Pong  needs client

component App
  mutation pong: Other
  action check
    send pong = ping()
"), "ping()", 1, Stage::Checking),
    right: main!("\
shape Pong
  ok: boolean

shape Other
  ok: boolean

send ping(): Pong  needs client

component App
  mutation pong: Pong
  action check
    send pong = ping()
"),
};
