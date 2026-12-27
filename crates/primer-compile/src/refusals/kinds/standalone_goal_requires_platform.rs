#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 464;

/// A top-level `goal` line while compiling for the standalone target
/// (`--standalone` / `platform = "standalone"`).
pub const STANDALONE_GOAL_REQUIRES_PLATFORM: Kind = Kind {
    id: "standalone.goal_requires_platform",
    unit: Unit::Place,
    rule: "A top-level `goal` measures server-attributed conversion windows on Nuxie Cloud and is not available in standalone builds.",
    fix: "Remove the `goal` line and report outcomes through a local `send ...  needs client` hook, or target `--platform nuxie`.",
    wrong: wrong_standalone(
        main!("\
goal \"completed\" within 14d

event client started()

component App
  on started
    run
  action run
    exit
"),
        "goal \"completed\" within 14d",
        0,
        Stage::Checking,
    ),
    right: main!("\
event client started()

component App
  on started
    run
  action run
    exit
"),
};
