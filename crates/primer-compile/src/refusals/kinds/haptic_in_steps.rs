#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 475;

/// A `haptic` line inside a `send server` or `source server` steps block.
pub const HAPTIC_IN_STEPS: Kind = Kind {
    id: "haptic.in_steps",
    unit: Unit::Place,
    rule: "A `haptic` runs on the person's device and cannot appear inside a server `send` or `source` steps block.",
    fix: "Move `haptic` into a client action, such as the `then` action of a `mutation`.",
    wrong: wrong(
        main!("\
event client started()

send notify()  needs server
  haptic \"success\"

component App
  on started
    go
  action go
    notify()
"),
        "haptic \"success\"",
        0,
        Stage::Checking,
    ),
    right: main!("\
event client started()

send notify()  needs server

component App
  on started
    go
  action go
    haptic \"success\"
    notify()
"),
};
