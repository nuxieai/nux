#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 271;
pub(crate) const READER: bool = true;

/// PROPOSED (UNIV-7398): a `take` written inside a component, an action, a
/// view, a field list or another block rather than at the top of a file.
pub const TAKE_PLACE: Kind = Kind {
    id: "take.place",
    unit: Unit::Place,
    rule: "A `take` is written at the top of a file of the Experience, never inside a component, an action, a view or another block.",
    fix: "Move the `take` to the top of the file, with no indentation.",
    wrong: wrong(main!("\
event client started()

component App
  on started
    finish
  action finish
    exit
  take departure
    event started
    expect ended
"), "take departure", 0, Stage::Checking),
    right: main!("\
event client started()

take departure
  event started
  expect ended

component App
  on started
    finish
  action finish
    exit
"),
};
