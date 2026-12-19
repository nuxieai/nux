#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 474;

/// A `haptic` intensity literal outside `0..=1` or non-finite.
pub const HAPTIC_INTENSITY: Kind = Kind {
    id: "haptic.intensity",
    unit: Unit::Place,
    rule: "A haptic `intensity=` must be a finite number from `0` to `1`.",
    fix: "Write a number between `0` and `1`, such as `intensity=0.8`.",
    wrong: wrong(
        main!("\
event client tapped()

component App
  on tapped
    go
  action go
    haptic \"medium\" intensity=1.5
"),
        "1.5",
        0,
        Stage::Checking,
    ),
    right: main!("\
event client tapped()

component App
  on tapped
    go
  action go
    haptic \"medium\" intensity=0.8
"),
};
