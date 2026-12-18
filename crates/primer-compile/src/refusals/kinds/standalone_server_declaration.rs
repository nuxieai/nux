#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 463;

/// A `server` declaration (`source server`, `send server`, `resource server`,
/// `event server`, or `send server` steps block) while compiling for the
/// standalone target (`--standalone` / `platform = "standalone"`).
pub const STANDALONE_SERVER_DECLARATION: Kind = Kind {
    id: "standalone.server_declaration",
    unit: Unit::Place,
    rule: "Standalone builds have no Nuxie server runtime and cannot declare `source server`, `send server`, `resource server`, or `event server`.",
    fix: "Change `server` to `client` so the host app answers it (removing any indented steps body and implementing it in the host), or target `--platform nuxie`.",
    wrong: wrong_standalone(
        main!("\
send server sync(id: string)

event client started()

component App
  on started
    run
  action run
    sync(id=\"user_1\")
    exit
"),
        "server",
        0,
        Stage::Checking,
    ),
    right: main!("\
send client sync(id: string)

event client started()

component App
  on started
    run
  action run
    sync(id=\"user_1\")
    exit
"),
};
