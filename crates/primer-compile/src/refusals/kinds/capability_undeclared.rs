#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 490;

/// A call or read of a capability-bearing library extern or resource whose
/// derived capability identifier is not listed in `[capabilities].required`
/// in `nux.toml`.
pub const CAPABILITY_UNDECLARED: Kind = Kind {
    id: "capability.undeclared",
    unit: Unit::Place,
    rule: "Every capability required by library externs and resources used in a program must be declared in `[capabilities].required` in `nux.toml` when capability enforcement is active.",
    fix: "Add the missing capability identifier to `[capabilities].required` in `nux.toml`, or remove this usage.",
    wrong: wrong_with_catalog(
        main!("\
use ping from \"acme/ops\"

event client started()

component App
  on started
    run
  action run
    ping()
    exit
"),
        &[File {
            path: "acme/ops",
            text: "\
// @capability ops.ping effect=read draft_required=false
send client ping()
",
        }],
        crate::CatalogSpec::SANDBOXED,
        Some(&[]),
        "main",
        "ping()",
        0,
        Stage::Checking,
    ),
    right: main!("\
event client started()

component App
  on started
    run
  action run
    exit
"),
};
