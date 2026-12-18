#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 173;

/// PROPOSED: a `valid` that is not handed one value of a shape with a
/// rule on a field it reads inward, so it could only ever be true.
pub const VALID_ARGUMENT: Kind = Kind {
    id: "valid.argument",
    unit: Unit::Place,
    rule: "`valid` takes one value of a shape that has a rule on a field.",
    fix: "Add the rule after a field's type, or take out the check: a shape with no rules always passes.",
    wrong: wrong(main!("\
shape Profile
  name: string

component App
  state profile: Profile = Profile(name=\"\")
  derive ready = valid(profile)
"), "valid(profile)", 0, Stage::Checking),
    right: main!("\
shape Profile
  name: string  required

component App
  state profile: Profile = Profile(name=\"\")
  derive ready = valid(profile)
"),
};
