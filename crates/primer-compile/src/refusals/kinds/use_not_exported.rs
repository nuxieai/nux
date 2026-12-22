#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 493;

/// Importing a private (non-exported) declaration from a file that uses
/// explicit `export` declarations.
pub const USE_NOT_EXPORTED: Kind = Kind {
    id: "use.not_exported",
    unit: Unit::Place,
    rule: "When a file uses `export`, only declarations marked `export` (or re-exported with `export use`) can be brought into another file.",
    fix: "Add `export` to the declaration in the target file, or import one of the names it exports.",
    wrong: wrong(
        &[
            File {
                path: "main.pr",
                text: "\
use secret from \"helpers\"

component App
  derive value = secret()
",
            },
            File {
                path: "helpers.pr",
                text: "\
export fn open_value(): number = 1

fn secret(): number = 2
",
            },
        ],
        "secret",
        0,
        Stage::Checking,
    ),
    right: &[
        File {
            path: "main.pr",
            text: "\
use secret from \"helpers\"

component App
  derive value = secret()
",
        },
        File {
            path: "helpers.pr",
            text: "\
export fn open_value(): number = 1

export fn secret(): number = 2
",
        },
    ],
};
