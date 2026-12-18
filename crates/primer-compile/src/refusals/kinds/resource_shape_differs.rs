#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 92;

/// PROPOSED: a type written on a read of a source that declares its
/// answer, and is another type. A `let` in steps is refused with it the
/// same way.
pub const RESOURCE_SHAPE_DIFFERS: Kind = Kind {
    id: "resource.shape_differs",
    unit: Unit::Place,
    rule: "A type written on a read of a source that declares its answer is that answer's type.",
    fix: "Take the type off, or write the source's.",
    wrong: wrong(main!("\
use product from \"nux/store\"

shape Plan
  name: string

component App
  resource annual: Plan = product(ios=\"app.pro.yearly\", android=\"pro:yearly\")
"), "Plan", 1, Stage::Checking),
    right: main!("\
use product from \"nux/store\"

shape Plan
  name: string

component App
  resource annual = product(ios=\"app.pro.yearly\", android=\"pro:yearly\")
"),
};
