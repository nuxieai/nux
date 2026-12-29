#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 515;

/// A `theme from "..."` chain that refers back to itself directly or through
/// another module.
pub const THEME_CIRCLE: Kind = Kind {
    id: "theme.circle",
    unit: Unit::Place,
    rule: "A `theme from` chain never refers back to itself, directly or through another module.",
    fix: "Point `theme from` at a base module whose own theme does not extend this one, or drop `from`.",
    wrong: wrong(
        main!(
            "\
theme from \"main\"
  ink = #111111

event client started()

component App
  on started
    go
  action go
    exit
"
        ),
        "\"main\"",
        0,
        Stage::Checking,
    ),
    right: main!(
        "\
theme
  ink = #111111

event client started()

component App
  on started
    go
  action go
    exit
"
    ),
};
