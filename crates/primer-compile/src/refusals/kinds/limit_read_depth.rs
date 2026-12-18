#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 226;

/// PROPOSED: a value that reads others, through expressions and what is
/// worked out where it is read, deeper than
/// [`crate::limits::MAX_EMIT_DEPTH`].
pub const LIMIT_READ_DEPTH: Kind = Kind {
    id: "limit.read_depth",
    unit: Unit::Place,
    rule: "A value reads others through at most 256 levels, counting each expression inside another and each function, derive and action worked out where it is read.",
    fix: "Store a value worked out partway in a state, or shorten the chain of values that read each other.",
    wrong: wrong(main!("\
event client started()

derive a = not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not true
derive b = not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not a
derive c = not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not b

component App
  derive d = c
  on started
    leave
  action leave
    exit
"), "not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not not true", 0, Stage::Writing),
    right: main!("\
event client started()

derive a = true
derive b = not a
derive c = not b

component App
  derive d = c
  on started
    leave
  action leave
    exit
"),
};
