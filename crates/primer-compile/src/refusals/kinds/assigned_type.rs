#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

/// A read of `nuxie/experiments`'s `assigned` ([`crate::library::ASSIGNED`])
/// whose written type is not an enum (or an optional of an enum) of at least
/// two versions. A read with no type is `resource.shape_missing`.
pub const ASSIGNED_TYPE: Kind = Kind {
    id: "assigned.type",
    unit: Unit::Place,
    rule: "A read of `assigned` states at least two versions as `enum<…>`, or `option<enum<…>>` when people may be held out.",
    fix: "Write the versions as an enum of at least two quoted names: `resource headline: enum<\"calm\", \"sleep\"> = assigned(\"headline\")`.",
    wrong: wrong(main!("\
use assigned from \"nuxie/experiments\"

component App
  resource headline: string = assigned(\"headline\")
"), "string", 0, Stage::Checking),
    right: main!("\
use assigned from \"nuxie/experiments\"

component App
  resource headline: enum<\"calm\", \"sleep\"> = assigned(\"headline\")
"),
};
