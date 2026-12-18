#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 183;
pub(crate) const READER: bool = true;

/// PROPOSED: a declaration that lives in a component, written at the top of
/// a file.
pub const DECLARATION_OUTSIDE_COMPONENT: Kind = Kind {
    id: "declaration.outside_component",
    unit: Unit::Place,
    rule: "`props`, `state`, `action`, `view`, `on` and `task` are declared inside a component, never at the top of a file; so is a `resource` that asks a source, in the root.",
    fix: "Move it into the component it belongs to, indented beneath it.",
    wrong: wrong(main!("\
state count = 1

component App
"), "state count = 1", 0, Stage::Checking),
    right: main!("\
component App
  state count = 1
"),
};
