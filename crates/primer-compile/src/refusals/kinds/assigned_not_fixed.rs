#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

/// A read of `nuxie/experiments`'s `assigned` whose name, `split=` or
/// `holdout=` is not a fixed constant, or whose name is empty.
pub const ASSIGNED_NOT_FIXED: Kind = Kind {
    id: "assigned.not_fixed",
    unit: Unit::Place,
    rule: "An experiment's name, `split=` and `holdout=` are fixed when the plan is made: write literals, never state or expressions.",
    fix: "Write the name and `split=` as quoted text and `holdout=` as a whole number: `assigned(\"headline\", split=\"72 18\", holdout=10)`.",
    wrong: wrong(main!("\
use assigned from \"nuxie/experiments\"

component App
  state shares = \"80 20\"
  resource headline: enum<\"calm\", \"sleep\"> = assigned(\"headline\", split=shares)
"), "shares", 1, Stage::Checking),
    right: main!("\
use assigned from \"nuxie/experiments\"

component App
  resource headline: enum<\"calm\", \"sleep\"> = assigned(\"headline\", split=\"80 20\")
"),
};
