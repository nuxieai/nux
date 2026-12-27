#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 491;

/// A malformed `needs` capability pattern on a `resource`, `source`, `send`,
/// `tag`, or `export operation` declaration.
pub const CAPABILITY_INVALID_ANNOTATION: Kind = Kind {
    id: "capability.invalid_annotation",
    unit: Unit::Place,
    rule: "A `needs` clause must list valid core capabilities (`ui`, `client`, `server`, `host_ui`, `draft`) or lowercase dotted capability identifiers / `<param>` templates matching `string` parameters of the declaration, without duplicates.",
    fix: "Fix the `needs` clause to use valid capability names (for example `send ping()  needs ops.ping`).",
    wrong: wrong_with_libraries(
        main!("\
use ping from \"acme/bad\"

event client started()

component App
  on started
    run
  action run
    ping()
    exit
"),
        &[
            File {
                path: "acme/bad",
                text: "\
send ping()  needs Bad.Cap
",
            },
            File {
                path: "acme/good",
                text: "\
send ping()  needs ops.ping
",
            },
        ],
        "acme/bad",
        "Bad.Cap",
        0,
        Stage::Checking,
    ),
    right: main!("\
use ping from \"acme/good\"

event client started()

component App
  on started
    run
  action run
    ping()
    exit
"),
};
