#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 461;

/// A declaration inside an external `[lib]` package that is not allowed there:
/// any server declaration (`needs server`, `event server`) or app-root-only
/// block (`routes`, `goal`, `test`, `take`, `person`, test settings).
/// Reusable UI and client declarations (`component`, `style`, `theme`, `font`,
/// `keyframes`, `haptic`, `preview`, `shape`, `type`, `derive`, `fn`,
/// `event client`, client `resource`/`source`/`send`) are permitted.
pub const LIBRARY_DECLARATION: Kind = Kind {
    id: "library.declaration",
    unit: Unit::Place,
    rule: "An external library package may declare reusable UI and client-side declarations (`component`, `style`, `theme`, `font`, `keyframes`, `haptic`, `preview`, `shape`, `type`, `derive`, `fn`, `event client`, and client `resource`/`source`/`send`); `needs server` declarations, `event server`, `routes`, `goal`, `test`, `take`, and `person` blocks are refused.",
    fix: "Keep external library packages to UI and client declarations (`component`, `style`, `theme`, `font`, `keyframes`, `haptic`, `preview`, `shape`, `type`, `derive`, `fn`, `event client`, client `resource`/`source`/`send`), or move this declaration into an Experience file.",
    wrong: wrong_with_libraries(
        main!("\
use sync from \"acme/account\"

event client started()

component App
  on started
    run
  action run
    sync(id=\"user_1\")
    exit
"),
        &[File {
            path: "acme/account",
            text: "\
send sync(id: string)  needs server
",
        }],
        "acme/account",
        "needs server",
        0,
        Stage::Checking,
    ),
    right: main!("\
send sync(id: string)  needs server

event client started()

component App
  on started
    run
  action run
    sync(id=\"user_1\")
    exit
"),
};
