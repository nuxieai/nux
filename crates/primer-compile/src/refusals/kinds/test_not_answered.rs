#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 107;
pub(crate) const WRITTEN: &[&str] = &["CountAnswered", "HostKeyDerive", "HostKeyNoKey", "GivenDerive", "GivenHeldAfterStart"];

/// PROPOSED: no document has an id for a `given` that names something no
/// host answers, or that the program never asks. A `given` sets what a
/// host answers (a resource, a field of one, a key of one keyed by an
/// enum and the fields below it, the resource read whole or through the
/// root's `derive` that is exactly that read), and the plan has a row for
/// it only where the program reads it (UNIV-6445, UNIV-6494).
pub const TEST_NOT_ANSWERED: Kind = Kind {
    id: "test.not_answered",
    unit: Unit::Place,
    rule: "A test's `given` sets what a host answers that the program reads: a resource, its field or key. Before a test's first step, `given` on a read of the root sets the answer the Experience starts with, whole or one field: `given headline = \"sleep\"`. State is set by the program's own actions.",
    fix: "Give what a host answers and the program reads: a resource, its field or key, or a read of the root before the test's first step.",
    wrong: wrong_in(tested!("\
use customer from \"nuxie/person\"

shape Customer
  plan: option<string>

event client started()

component App
  resource who: Customer = customer()
  state plan = \"free\"
  on started
    leave
  action leave
    if who.plan == none or who.plan == some(\"free\")
      exit
", "\
test \"it leaves\"
  given plan = \"pro\"
  event started
  expect ended
"), "main.test", "plan", 0, Stage::Checking),
    right: tested!("\
use customer from \"nuxie/person\"

shape Customer
  plan: option<string>

event client started()

component App
  resource who: Customer = customer()
  state plan = \"free\"
  on started
    leave
  action leave
    if who.plan == none or who.plan == some(\"free\")
      exit
", "\
test \"it leaves\"
  given who.plan = \"pro\"
  event started
  expect ended
"),
};
