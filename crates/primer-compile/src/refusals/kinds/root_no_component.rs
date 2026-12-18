#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 275;
pub(crate) const WHOLE_FILE: bool = true;

/// PROPOSED: a root file that declares no component. Refused about the whole
/// file.
pub const ROOT_NO_COMPONENT: Kind = Kind {
    id: "root.no_component",
    unit: Unit::Compile,
    rule: "The root file declares a component, and its first component is the program.",
    fix: "Declare the program's component in the root file.",
    wrong: wrong(main!("\
shape Level
  low: number
"), "", 0, Stage::Checking),
    right: main!("\
shape Level
  low: number

component App
"),
};
