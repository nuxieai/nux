#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 461;

/// A declaration inside an external `.pr` package that is not allowed there:
/// any cloud/server declaration (`needs cloud`, `source server`, `send server`,
/// `resource server`, `event server`), or a non-declaration item (`component`,
/// `style`, `theme`, `font`, `keyframes`, `routes`, `goal`, `test`, `take`,
/// `preview`, `person`).
pub const LIBRARY_DECLARATION: Kind = Kind {
    id: "library.declaration",
    unit: Unit::Place,
    rule: "An external library package may declare only client-side declarations (`shape`, `event client`, `resource`/`source`/`send` with client `needs`, `derive`, `fn`); `needs server` declarations, `event server`, components, styles, themes, fonts, keyframes, routes, goals, and tests are refused.",
    fix: "Keep external library packages to client declarations (`shape`, `event client`, `resource`/`source`/`send` with `needs client` or `needs ui`, `derive`, `fn`), or move this declaration into an Experience file.",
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
