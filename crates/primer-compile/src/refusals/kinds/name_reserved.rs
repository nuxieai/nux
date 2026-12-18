#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 101;

/// PROPOSED: no document has an id for a declaration named like a word of
/// the language. A word means itself wherever its namespace is written
/// (types, or values and lines), so nothing that lives there takes its
/// name. The same for an element's `id` that is a name an object takes on
/// its own: `root`, every component's root object, or empty text, the
/// name of an object with no `id`; within a component a scene name
/// denotes one object (UNIV-6445).
pub const NAME_RESERVED: Kind = Kind {
    id: "name.reserved",
    unit: Unit::Place,
    rule: "A word of the language means itself wherever it is written, so no declaration in its namespace takes its name, and no element's `id` is `root` or empty.",
    fix: "Rename it.",
    wrong: wrong(main!("\
component App
  state exit = 1
"), "exit", 0, Stage::Checking),
    right: main!("\
component App
  state exiting = 1
"),
};
