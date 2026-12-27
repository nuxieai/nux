#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 462;

/// An import from a Nuxie Cloud platform library (`nuxie/*`) while compiling
/// for the standalone target (`--standalone` / `platform = "standalone"`).
pub const STANDALONE_PLATFORM_LIBRARY: Kind = Kind {
    id: "standalone.platform_library",
    unit: Unit::Place,
    rule: "Standalone builds cannot import Nuxie Cloud platform libraries under `nuxie/`; only open-core `nux/` libraries, external packages, and local files are available offline.",
    fix: "Replace this import with a `nux/` library, a local `needs device` / `needs ui` declaration, or an external package; or target `--platform nuxie`.",
    wrong: wrong_standalone(
        main!("\
use track from \"nuxie/person\"

event client started()

component App
  on started
    run
  action run
    track(name=\"opened\")
    exit
"),
        "\"nuxie/person\"",
        0,
        Stage::Checking,
    ),
    right: main!("\
send track(name: string)  needs device

event client started()

component App
  on started
    run
  action run
    track(name=\"opened\")
    exit
"),
};
