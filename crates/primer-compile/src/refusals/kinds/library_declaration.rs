#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 461;

/// A declaration inside an external `.pr` package that is not allowed there:
/// any `server` declaration (`source server`, `send server`, `resource server`,
/// `event server`), or a non-declaration item (`component`, `style`, `theme`,
/// `font`, `keyframes`, `routes`, `goal`, `test`, `take`, `preview`, `person`).
pub const LIBRARY_DECLARATION: Kind = Kind {
    id: "library.declaration",
    unit: Unit::Place,
    rule: "An external library package may declare only client-side declarations (`shape`, `resource client`, `event client`, `source client`, `send client`, `derive`, `fn`); `server` declarations, components, styles, themes, fonts, keyframes, routes, goals, and tests are refused.",
    fix: "Keep external library packages to client declarations (`shape`, `resource client`, `event client`, `source client`, `send client`, `derive`, `fn`), or move this declaration into an Experience file.",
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
send server sync(id: string)
",
        }],
        "acme/account",
        "server",
        0,
        Stage::Checking,
    ),
    right: main!("\
send server sync(id: string)

event client started()

component App
  on started
    run
  action run
    sync(id=\"user_1\")
    exit
"),
};
