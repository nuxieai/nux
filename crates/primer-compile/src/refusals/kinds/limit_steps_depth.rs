#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 272;

/// PROPOSED (UNIV-6819): sends with steps that start one another deeper
/// than [`crate::limits::MAX_STEPS_DEPTH`].
pub const LIMIT_STEPS_DEPTH: Kind = Kind {
    id: "limit.steps_depth",
    unit: Unit::Place,
    rule: "A send's steps start sends with steps of their own at most 8 deep, counting the first.",
    fix: "Do part of the work in place, in the steps that call it, rather than in a send of its own.",
    wrong: wrong(main!("\
event client started()

send server noted(n: number)

send server s1(n: number)
  s2(n=n)

send server s2(n: number)
  s3(n=n)

send server s3(n: number)
  s4(n=n)

send server s4(n: number)
  s5(n=n)

send server s5(n: number)
  s6(n=n)

send server s6(n: number)
  s7(n=n)

send server s7(n: number)
  s8(n=n)

send server s8(n: number)
  s9(n=n)

send server s9(n: number)
  noted(n=n)

component App
  on started
    start
  action start
    s1(n=1)
"), "s1", 0, Stage::Checking),
    right: main!("\
event client started()

send server noted(n: number)

send server s1(n: number)
  noted(n=n)

send server s2(n: number)
  s3(n=n)

send server s3(n: number)
  s4(n=n)

send server s4(n: number)
  s5(n=n)

send server s5(n: number)
  s6(n=n)

send server s6(n: number)
  s7(n=n)

send server s7(n: number)
  s8(n=n)

send server s8(n: number)
  s9(n=n)

send server s9(n: number)
  noted(n=n)

component App
  on started
    start
  action start
    s1(n=1)
"),
};
