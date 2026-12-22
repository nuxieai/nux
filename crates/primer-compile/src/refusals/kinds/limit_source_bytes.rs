#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 216;
pub(crate) const READER: bool = true;
pub(crate) const WHOLE_FILE: bool = true;

/// PROPOSED: a file longer than the reader reads
/// ([`crate::limits::MAX_SOURCE_BYTES`]). Refused about the whole file.
/// Its wrong program is padded past the limit ([`Example::padding`]).
pub const LIMIT_SOURCE_BYTES: Kind = Kind {
    id: "limit.source_bytes",
    unit: Unit::Place,
    rule: "A file is at most 16 MiB.",
    fix: "Split it into smaller files, and bring names in from them with `use`.",
    wrong: Example { files: main!("\
component App
"), root: "main", at: Mark { file: "main", text: "", nth: 0 }, stage: Stage::Reading, padding: crate::limits::MAX_SOURCE_BYTES, assets: &[], drawings: &[], libraries: &[], standalone: false, catalog: None, declared_capabilities: None },
    right: main!("\
component App
  state count = 1
"),
};
