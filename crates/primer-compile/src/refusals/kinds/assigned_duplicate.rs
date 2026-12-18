#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

/// Two reads of `nuxie/experiments`'s `assigned` in one Experience naming
/// the same experiment.
pub const ASSIGNED_DUPLICATE: Kind = Kind {
    id: "assigned.duplicate",
    unit: Unit::Place,
    rule: "Each experiment name is read by one `assigned` resource in an Experience.",
    fix: "Read the experiment once and share that resource, or give the second experiment a different name.",
    wrong: wrong(main!("\
use assigned from \"nuxie/experiments\"

component App
  resource first: enum<\"calm\", \"sleep\"> = assigned(\"headline\")
  resource second: enum<\"calm\", \"sleep\"> = assigned(\"headline\")
"), "\"headline\"", 1, Stage::Checking),
    right: main!("\
use assigned from \"nuxie/experiments\"

component App
  resource headline: enum<\"calm\", \"sleep\"> = assigned(\"headline\")
"),
};
