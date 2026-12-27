//! `operation.unused_need`: a capability declared in an `export operation`'s
//! `needs` clause that its body does not use.

use std::borrow::Cow;

use primer_plan::Tables;

use super::{Example, Kind, Warned};
use crate::check::meter::Meter;
use crate::checked::Checked;
use crate::refusals::{File, Mark};

const WARNED: &str = "\
shape Out
  ok: boolean

export operation ping(): Out  needs ops.unused
  Out(ok=true)

event client started()

component App
  on started
    done
  action done
    exit
";

const QUIET: &str = "\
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
";

/// A capability declared in an `export operation`'s `needs` clause that no
/// extern call or library resource read in its body uses.
pub const KIND: Kind = Kind {
    id: "operation.unused_need",
    rule: "An `export operation`'s `needs` clause should list only the capabilities its body actually uses.",
    fix: "Remove the unused capability from the operation's `needs` clause.",
    warned: Example {
        files: &[File { path: "main.pr", text: WARNED }],
        root: "main",
        at: Mark { file: "main", text: "ops.unused", nth: 0 },
        assets: &[],
        targets: &[],
    },
    quiet: &[File { path: "main.pr", text: QUIET }],
};

pub(super) fn find(program: &Checked, _tables: &Tables, meter: &Meter) -> Vec<Warned> {
    let mut out = Vec::new();
    for item in meter.each(&program.operation_unused_needs) {
        out.push(Warned {
            file: item.file.0,
            at: item.span,
            kind: KIND,
            message: format!(
                "`export operation {}` declares `needs {}`, which its body never uses",
                item.operation, item.capability
            ),
            fix: Cow::Borrowed(KIND.fix),
            write: item.edit.clone(),
            also: Vec::new(),
        });
    }
    out
}
