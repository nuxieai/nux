#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

/// A read of `nuxie/experiments`'s `assigned` that passes `holdout=` while
/// stating a plain `enum<…>` instead of `option<enum<…>>`: a held-out person
/// reads `none`.
pub const ASSIGNED_HOLDOUT_OPTION: Kind = Kind {
    id: "assigned.holdout_option",
    unit: Unit::Place,
    rule: "With `holdout=`, a held-out person reads `none`, so the read's type is `option<enum<…>>`.",
    fix: "Wrap the enum in `option<…>`: `resource headline: option<enum<\"calm\", \"sleep\">> = assigned(\"headline\", holdout=10)`.",
    wrong: wrong(main!("\
use assigned from \"nuxie/experiments\"

component App
  resource headline: enum<\"calm\", \"sleep\"> = assigned(\"headline\", holdout=10)
"), "enum<\"calm\", \"sleep\">", 0, Stage::Checking),
    right: main!("\
use assigned from \"nuxie/experiments\"

component App
  resource headline: option<enum<\"calm\", \"sleep\">> = assigned(\"headline\", holdout=10)
"),
};
