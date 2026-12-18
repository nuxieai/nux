#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 91;

/// A read of a source that does not say what it answers, with no type
/// written after the read's name (`plans/nux-grammar-refusals-and-order.md`,
/// section 3). A `let` in steps is refused with it the same way.
pub const RESOURCE_SHAPE_MISSING: Kind = Kind {
    id: "resource.shape_missing",
    unit: Unit::Place,
    rule: "A read of a source that does not say what it answers says it: the type after the read's name.",
    fix: "Write the answer's type after the name: a `shape` declared for it, or the values it holds, each quoted, inside `enum<` and `>`.",
    wrong: wrong(main!("\
use assigned from \"nuxie/experiments\"

component App
  resource headline = assigned(\"headline\")
"), "headline", 0, Stage::Checking),
    right: main!("\
use assigned from \"nuxie/experiments\"

component App
  resource headline: enum<\"calm\", \"sleep\"> = assigned(\"headline\")
"),
};
