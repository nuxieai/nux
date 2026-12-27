#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 83;

/// PROPOSED: a send that has an answer type written as a plain line. Its
/// answer has to land somewhere.
pub const SEND_NO_MUTATION: Kind = Kind {
    id: "send.no_mutation",
    unit: Unit::Place,
    rule: "A send with an answer type is sent into a `mutation` of the root, which holds its answer: `send bought = purchase(product)`. Only a send with no answer type is written as a line of its own.",
    fix: "Declare `mutation name: Answer` in the root and write `send name = call(…)`.",
    wrong: wrong(main!("\
shape Pong
  ok: boolean

send ping(): Pong  needs client

component App
  mutation pong: Pong
  action check
    ping()
"), "ping()", 1, Stage::Checking),
    right: main!("\
shape Pong
  ok: boolean

send ping(): Pong  needs client

component App
  mutation pong: Pong
  action check
    send pong = ping()
"),
};
