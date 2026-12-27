#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 273;

/// PROPOSED (UNIV-6819): more `let`s that wait for an answer, across every
/// send's steps, than [`crate::limits::MAX_STEPS_AWAITED`].
pub const LIMIT_STEPS_LETS: Kind = Kind {
    id: "limit.steps_lets",
    unit: Unit::Place,
    rule: "The steps of every send together wait for at most 64 answers: each `let` of a send with an answer type is one.",
    fix: "Wait for fewer answers: hold one answer that carries what several would, from a send that does more on the server.",
    wrong: wrong(main!("\
event client started()

shape Mark
  id: string

send marked(n: number): Mark  needs server

send many(n: number)  needs server
  let a0 = marked(n=n)
  let a1 = marked(n=n)
  let a2 = marked(n=n)
  let a3 = marked(n=n)
  let a4 = marked(n=n)
  let a5 = marked(n=n)
  let a6 = marked(n=n)
  let a7 = marked(n=n)
  let a8 = marked(n=n)
  let a9 = marked(n=n)
  let a10 = marked(n=n)
  let a11 = marked(n=n)
  let a12 = marked(n=n)
  let a13 = marked(n=n)
  let a14 = marked(n=n)
  let a15 = marked(n=n)
  let a16 = marked(n=n)
  let a17 = marked(n=n)
  let a18 = marked(n=n)
  let a19 = marked(n=n)
  let a20 = marked(n=n)
  let a21 = marked(n=n)
  let a22 = marked(n=n)
  let a23 = marked(n=n)
  let a24 = marked(n=n)
  let a25 = marked(n=n)
  let a26 = marked(n=n)
  let a27 = marked(n=n)
  let a28 = marked(n=n)
  let a29 = marked(n=n)
  let a30 = marked(n=n)
  let a31 = marked(n=n)
  let a32 = marked(n=n)
  let a33 = marked(n=n)
  let a34 = marked(n=n)
  let a35 = marked(n=n)
  let a36 = marked(n=n)
  let a37 = marked(n=n)
  let a38 = marked(n=n)
  let a39 = marked(n=n)
  let a40 = marked(n=n)
  let a41 = marked(n=n)
  let a42 = marked(n=n)
  let a43 = marked(n=n)
  let a44 = marked(n=n)
  let a45 = marked(n=n)
  let a46 = marked(n=n)
  let a47 = marked(n=n)
  let a48 = marked(n=n)
  let a49 = marked(n=n)
  let a50 = marked(n=n)
  let a51 = marked(n=n)
  let a52 = marked(n=n)
  let a53 = marked(n=n)
  let a54 = marked(n=n)
  let a55 = marked(n=n)
  let a56 = marked(n=n)
  let a57 = marked(n=n)
  let a58 = marked(n=n)
  let a59 = marked(n=n)
  let a60 = marked(n=n)
  let a61 = marked(n=n)
  let a62 = marked(n=n)
  let a63 = marked(n=n)
  let a64 = marked(n=n)

component App
  on started
    start
  action start
    many(n=1)
"), "many", 0, Stage::Checking),
    right: main!("\
event client started()

shape Mark
  id: string

send marked(n: number): Mark  needs server

send many(n: number)  needs server
  let a0 = marked(n=n)

component App
  on started
    start
  action start
    many(n=1)
"),
};
