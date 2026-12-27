#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 465;

/// A root `task` that requires a remote server scheduler (`when not app.open`
/// or `needs server`) while compiling for the standalone target (`--standalone`).
pub const STANDALONE_SERVER_ONLY_TASK: Kind = Kind {
    id: "standalone.server_only_task",
    unit: Unit::Place,
    rule: "A standalone Experience has no remote server scheduler; a root `task` in standalone mode cannot declare `needs server` or require `not app.open`.",
    fix: "Remove `needs server` / `not app.open` (use `needs ui` for foreground tasks), or target `--platform nuxie`.",
    wrong: wrong_standalone(
        main!("\
use app from \"nux/app\"
event client started()

component App
  state armed = false
  state fired = false

  on started
    arm

  task follow_up  when armed and not app.open
    after(1h, finish)

  action arm
    armed = true

  action finish
    fired = true
"),
        "armed and not app.open",
        0,
        Stage::Checking,
    ),
    right: main!("\
event client started()

component App
  state armed = false
  state fired = false

  on started
    arm

  task follow_up  when armed  needs ui
    after(1h, finish)

  action arm
    armed = true

  action finish
    fired = true
"),
};
