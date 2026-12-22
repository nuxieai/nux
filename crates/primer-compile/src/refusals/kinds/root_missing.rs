#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 276;
pub(crate) const WHOLE_FILE: bool = true;

/// PROPOSED: a root that is none of the files handed in. Refused about the
/// first file handed in.
pub const ROOT_MISSING: Kind = Kind {
    id: "root.missing",
    unit: Unit::Compile,
    rule: "The root a program names is one of its files, named by its path without `.pr`.",
    fix: "Hand in the root file, or name the root by its path.",
    wrong: Example { files: &[File { path: "app.pr", text: "\
component App
" }], root: "main", at: Mark { file: "app", text: "", nth: 0 }, stage: Stage::Checking, padding: 0, assets: &[], drawings: &[], libraries: &[], standalone: false, catalog: None, declared_capabilities: None },
    right: main!("\
component App
"),
};
