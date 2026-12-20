#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 487;

/// Two top-level `haptic` declarations with the same name in one Experience.
pub const HAPTIC_TWICE: Kind = Kind {
    id: "haptic.twice",
    unit: Unit::Place,
    rule: "A top-level `haptic` declaration has a name no other `haptic` declaration of the Experience has: actions and `keyframes` name it from any file.",
    fix: "Rename one of the two `haptic` declarations, or remove the duplicate.",
    wrong: wrong(
        main!("\
haptic confirm = \"success\"
haptic confirm = \"light\"

event client tapped()

component App
  on tapped
    go
  action go
    haptic \"confirm\"
"),
        "confirm",
        1,
        Stage::Checking,
    ),
    right: main!("\
haptic confirm = \"success\"
haptic tap = \"light\"

event client tapped()

component App
  on tapped
    go
  action go
    haptic \"confirm\"
"),
};
