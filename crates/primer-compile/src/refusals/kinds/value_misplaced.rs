#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 229;

/// PROPOSED: a value written where its kind is not read: a percent, a color
/// or a value with `=>` outside a view, a time of day outside `after(next …)`.
pub const VALUE_MISPLACED: Kind = Kind {
    id: "value.misplaced",
    unit: Unit::Place,
    rule: "A percent, a color and a value with `=>` are written only in a view, and a time of day only in `after(next …)`; elsewhere a share is a number, `0.5`.",
    fix: "Write it in a view, or as a value of the type its place takes: a share is `0.5`.",
    wrong: wrong(main!("\
component App
  state width = 50%
"), "50%", 0, Stage::Checking),
    right: main!("\
component App
  state width = 0.5
"),
};
