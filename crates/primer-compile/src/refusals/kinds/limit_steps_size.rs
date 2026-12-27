#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 274;

/// PROPOSED (UNIV-6819): steps written as more lines than
/// [`crate::limits::MAX_STEPS_LINES`] once cut at each `let` that waits.
pub const LIMIT_STEPS_SIZE: Kind = Kind {
    id: "limit.steps_size",
    unit: Unit::Place,
    rule: "A send's steps are written as at most 1024 lines. A `let` that waits inside an `if` writes the lines after the `if` again for each way of reaching them, so each such `if` multiplies what follows it.",
    fix: "Move the inner part, an `if` that waits and the lines after it, to a send of its own, and call that send.",
    wrong: wrong(main!("\
event client started()

shape Mark
  id: string

send marked(n: number): Mark  needs server
send noted(n: number)  needs server

send grow(n: number)  needs server
  if n > 0
    let a0 = marked(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  if n > 1
    let a1 = marked(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  if n > 2
    let a2 = marked(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  if n > 3
    let a3 = marked(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  if n > 4
    let a4 = marked(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  if n > 5
    let a5 = marked(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  if n > 6
    let a6 = marked(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  if n > 7
    let a7 = marked(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  if n > 8
    let a8 = marked(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  if n > 9
    let a9 = marked(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  if n > 10
    let a10 = marked(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  if n > 11
    let a11 = marked(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  if n > 12
    let a12 = marked(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)

component App
  on started
    start
  action start
    grow(n=1)
"), "grow", 0, Stage::Checking),
    right: main!("\
event client started()

shape Mark
  id: string

send marked(n: number): Mark  needs server
send noted(n: number)  needs server

send grow(n: number)  needs server
  if n > 0
    let a0 = marked(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  if n > 1
    let a1 = marked(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)
  noted(n=n)

component App
  on started
    start
  action start
    grow(n=1)
"),
};
