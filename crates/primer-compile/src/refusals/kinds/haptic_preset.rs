#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 473;

/// An unknown haptic preset name in `haptic` or `expect haptic`.
pub const HAPTIC_PRESET: Kind = Kind {
    id: "haptic.preset",
    unit: Unit::Place,
    rule: "A `haptic` preset must be one of the 11 built-in presets (`\"selection\"`, `\"light\"`, `\"medium\"`, `\"heavy\"`, `\"soft\"`, `\"rigid\"`, `\"success\"`, `\"warning\"`, `\"error\"`, `\"nudge\"`, or `\"buzz\"`) or a declared `haptic` preset alias.",
    fix: "Replace the preset name with one of the 11 built-in haptic presets or a declared `haptic` preset alias.",
    wrong: wrong(
        main!("\
event client tapped()

component App
  on tapped
    go
  action go
    haptic \"thunder\"
"),
        "\"thunder\"",
        0,
        Stage::Checking,
    ),
    right: main!("\
event client tapped()

component App
  on tapped
    go
  action go
    haptic \"heavy\"
"),
};
