#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 463;

/// A cloud/server declaration (`needs cloud`, `source server`, `send server`,
/// `resource server`, `event server`, or `send server` steps block) while
/// compiling for the standalone target (`--standalone` / `platform = "standalone"`).
pub const STANDALONE_SERVER_DECLARATION: Kind = Kind {
    id: "standalone.server_declaration",
    unit: Unit::Place,
    rule: "Standalone builds have no Nuxie server runtime and cannot declare `needs cloud` externs, `send server` / `source server` step blocks, or `event server`.",
    fix: "Replace `needs cloud` with `needs device` (or `needs ui, device`) so the host app answers it (removing any indented steps body and implementing it in the host), or target `--platform nuxie`.",
    wrong: wrong_standalone(
        main!("\
send sync(id: string)  needs cloud

event client started()

component App
  on started
    run
  action run
    sync(id=\"user_1\")
    exit
"),
        "needs cloud",
        0,
        Stage::Checking,
    ),
    right: main!("\
send sync(id: string)  needs device

event client started()

component App
  on started
    run
  action run
    sync(id=\"user_1\")
    exit
"),
};
