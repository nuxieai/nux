#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 494;

/// An invalid `operation` declaration (missing `export`, declared outside the
/// root file, invalid name, duplicate name, non-JSON-serializable parameter
/// type, or non-shape return type).
pub const OPERATION_DECLARATION: Kind = Kind {
    id: "operation.declaration",
    unit: Unit::Place,
    rule: "An `operation` must be marked `export`, declared in the root file with a unique lowercase snake_case name, take JSON-serializable data parameters, and return a `shape`.",
    fix: "Write `export operation <name>(...): <Shape>` at the top of the root file.",
    wrong: wrong(
        main!("\
shape Out
  ok: boolean

operation ping(): Out
  Out(ok=true)

event client started()

component App
  on started
    done
  action done
    exit
"),
        "ping",
        0,
        Stage::Checking,
    ),
    right: main!("\
shape Out
  ok: boolean

export operation ping(): Out
  Out(ok=true)

event client started()

component App
  on started
    done
  action done
    exit
"),
};
