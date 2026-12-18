#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

/// A read of `nuxie/experiments`'s `assigned` whose `holdout=` is not a
/// whole number from 1 to 99.
pub const ASSIGNED_HOLDOUT: Kind = Kind {
    id: "assigned.holdout",
    unit: Unit::Place,
    rule: "`holdout=` is a whole number from 1 to 99, the percent of people held out who read `none`.",
    fix: "Write a whole number from 1 to 99, such as `holdout=10`, or omit `holdout=` to hold nobody out.",
    wrong: wrong(main!("\
use assigned from \"nuxie/experiments\"

component App
  resource headline: option<enum<\"calm\", \"sleep\">> = assigned(\"headline\", holdout=100)
"), "100", 0, Stage::Checking),
    right: main!("\
use assigned from \"nuxie/experiments\"

component App
  resource headline: option<enum<\"calm\", \"sleep\">> = assigned(\"headline\", holdout=10)
"),
};
