#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 90;

/// PROPOSED: a `resource` that asks a `send`. A send makes something
/// happen, and a resource asks again whenever an argument changes.
pub const SEND_READ: Kind = Kind {
    id: "send.read",
    unit: Unit::Place,
    rule: "A `resource` asks a `source`, which answers without changing anything, and asks again each time an argument changes. A `send` makes something happen, so no resource asks one: an action sends it into a mutation.",
    fix: "Declare what the resource asks with `source` in place of `send`, or send it into a mutation from an action.",
    wrong: wrong(main!("\
shape Free
  ok: boolean

send check(name: string): Free  needs server

component App
  state name = \"ada\"
  resource free = check(name=name)
"), "check(name=name)", 0, Stage::Checking),
    right: main!("\
shape Free
  ok: boolean

source check(name: string): Free  needs server

component App
  state name = \"ada\"
  resource free = check(name=name)
"),
};
