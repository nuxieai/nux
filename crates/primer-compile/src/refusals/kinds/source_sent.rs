#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 89;

/// PROPOSED: a `source` sent into a mutation, or made on a line. A source
/// changes nothing; a resource asks it.
pub const SOURCE_SENT: Kind = Kind {
    id: "source.sent",
    unit: Unit::Place,
    rule: "A `source` is read, never sent: a `resource` of the root asks it, `resource taken = check(name=name)`, and reads as its latest answer. What is sent into a mutation, or made on a line, is a `send`.",
    fix: "Ask the source with `resource name = source(…)` in the root and read the resource, or declare what makes something happen with `send`.",
    wrong: wrong(main!("\
shape Free
  ok: boolean

source check(name: string): Free  needs server

component App
  mutation free: Free
  action ask
    send free = check(name=\"ada\")
"), "check(name=\"ada\")", 0, Stage::Checking),
    right: main!("\
shape Free
  ok: boolean

source check(name: string): Free  needs server

component App
  state name = \"ada\"
  resource free = check(name=name)
"),
};
