#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 491;

/// A malformed `@capability` annotation comment on a library `resource`,
/// `source`, or `send` declaration.
pub const CAPABILITY_INVALID_ANNOTATION: Kind = Kind {
    id: "capability.invalid_annotation",
    unit: Unit::Place,
    rule: "A library `@capability` annotation must specify a valid lowercase dotted capability identifier or `<param>` template matching `string` parameters of the declaration, followed only by optional `effect=` and `draft_required=` metadata.",
    fix: "Fix the `@capability` annotation to use a valid capability pattern (for example `// @capability ops.read effect=read draft_required=false`).",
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
// @capability Bad.Cap
send client ping()
",
            },
            File {
                path: "acme/good",
                text: "\
// @capability ops.ping effect=read draft_required=false
send client ping()
",
            },
        ],
        "acme/bad",
        "// @capability Bad.Cap",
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
