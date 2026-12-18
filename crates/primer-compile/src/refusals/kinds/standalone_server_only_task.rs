#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 465;

/// A root `task` that can run while the person is away (requiring a server
/// scheduler) while compiling for the standalone target (`--standalone` /
/// `platform = "standalone"`).
pub const STANDALONE_SERVER_ONLY_TASK: Kind = Kind {
    id: "standalone.server_only_task",
    unit: Unit::Place,
    rule: "A standalone Experience has no Nuxie server to fire tasks while the person is away; every root `task` in standalone mode must hold only while `here`.",
    fix: "Gate the task's `when` condition on `here` (for example `when ready and here`), or target `--platform nuxie`.",
    wrong: wrong_standalone(
        main!("\
event client started()

component App
  state armed = false
  state fired = false

  on started
    arm

  task follow_up  when armed
    after(1h, finish)

  action arm
    armed = true

  action finish
    fired = true
"),
        "armed",
        1,
        Stage::Checking,
    ),
    right: main!("\
event client started()

component App
  state armed = false
  state fired = false

  on started
    arm

  task follow_up  when armed and here
    after(1h, finish)

  action arm
    armed = true

  action finish
    fired = true
"),
};
