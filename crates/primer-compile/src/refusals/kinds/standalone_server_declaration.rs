#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 463;

/// A server declaration (`needs server` resource/source/send/steps, or
/// `event server`) while compiling for the standalone target (`--standalone` /
/// `platform = "standalone"`).
pub const STANDALONE_SERVER_DECLARATION: Kind = Kind {
    id: "standalone.server_declaration",
    unit: Unit::Place,
    rule: "Standalone builds have no Nuxie server runtime and cannot declare `needs server` externs/steps or `event server`.",
    fix: "Replace `needs server` with `needs client` (or `needs ui, client`) so the host app answers it (removing any indented steps body and implementing it in the host), or target `--platform nuxie`.",
    wrong: wrong_standalone(
        main!("\
send sync(id: string)  needs server

event client started()

component App
  on started
    run
  action run
    sync(id=\"user_1\")
    exit
"),
        "needs server",
        0,
        Stage::Checking,
    ),
    right: main!("\
send sync(id: string)  needs client

event client started()

component App
  on started
    run
  action run
    sync(id=\"user_1\")
    exit
"),
};
