#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

/// A read of `nuxie/experiments`'s `assigned` whose `split=` is not positive
/// whole numbers separated by spaces, does not match the enum's version
/// count, or does not total 100 together with `holdout=`.
pub const ASSIGNED_SPLIT: Kind = Kind {
    id: "assigned.split",
    unit: Unit::Place,
    rule: "`split=` lists one positive whole number for each version of the enum, separated by spaces; together with `holdout=`, the numbers total 100.",
    fix: "Write one positive whole number per version in enum order so `split=` and `holdout=` total 100, such as `split=\"80 20\"` or `split=\"72 18\", holdout=10`, or omit `split=` to share evenly.",
    wrong: wrong(main!("\
use assigned from \"nuxie/experiments\"

component App
  resource headline: option<enum<\"calm\", \"sleep\">> = assigned(\"headline\", split=\"80 20\", holdout=10)
"), "\"80 20\"", 0, Stage::Checking),
    right: main!("\
use assigned from \"nuxie/experiments\"

component App
  resource headline: option<enum<\"calm\", \"sleep\">> = assigned(\"headline\", split=\"72 18\", holdout=10)
"),
};
