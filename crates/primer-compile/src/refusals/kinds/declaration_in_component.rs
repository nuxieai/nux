#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 95;
pub(crate) const READER: bool = true;

/// The redesign's `fact.in_component`, named for what it refuses: a
/// declaration of the top of a file written inside a component. The
/// reader refuses `use`, `component`, `shape` and `fn` there; the checker
/// refuses `resource` and `send`, which the reader reads in a component
/// so their lines are read whole.
pub const DECLARATION_IN_COMPONENT: Kind = Kind {
    id: "declaration.in_component",
    unit: Unit::Place,
    rule: "`use`, `component`, `shape`, `fn`, `resource`, `send` and `event` are declared at the top of a file, never inside a component.",
    fix: "Move it to the top of the file, outside any component.",
    wrong: wrong(main!("\
component App
  resource level: number  needs client
"), "resource level: number  needs client", 0, Stage::Checking),
    right: main!("\
resource level: number  needs client

component App
"),
};
