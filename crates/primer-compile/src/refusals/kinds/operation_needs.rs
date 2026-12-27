#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 497;

/// An `export operation` uses one or more capabilities (or `draft`) that are
/// not listed in its `needs` clause.
pub const OPERATION_NEEDS: Kind = Kind {
    id: "operation.needs",
    unit: Unit::Place,
    rule: "Every capability (and `draft` for draft-staging sends) used inside an `export operation` must be explicitly declared in its `needs` clause.",
    fix: "Add the missing capabilities to the operation's `needs` clause (for example `export operation summarize(): Summary  needs drafts.read`).",
    wrong: wrong_with_catalog(
        main!("\
use getItem from \"acme/ops\"

shape Out
  ok: boolean

export operation summarize(): Out
  let item = getItem()
  Out(ok=item.ok)

event client started()

component App
  on started
    done
  action done
    exit
"),
        &[File {
            path: "acme/ops",
            text: "\
shape Item
  ok: boolean

source getItem(): Item  needs ops.read
",
        }],
        crate::CatalogSpec::SANDBOXED,
        Some(&["ops.read"]),
        "main",
        "summarize",
        0,
        Stage::Checking,
    ),
    right: main!("\
use getItem from \"acme/ops\"

shape Out
  ok: boolean

export operation summarize(): Out  needs ops.read
  let item = getItem()
  Out(ok=item.ok)

event client started()

component App
  on started
    done
  action done
    exit
"),
};
