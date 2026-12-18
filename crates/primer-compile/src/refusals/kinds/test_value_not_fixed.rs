#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 114;
pub(crate) const WRITTEN: &[&str] = &["ExpectStateValue", "ExpectStateKey", "ExpectStateItem", "ExpectTextValue", "ExpectSentValue", "ExpectCalledValue", "CallValue", "EventValue", "HostKeyKey"];

/// PROPOSED: no document has an id for a value in a test that is not
/// written out. A test's value reads none of the component's state,
/// props or actions; the compiler also works out only
/// values written out (literals, enum values, lists and shapes of them)
/// (UNIV-6445).
pub const TEST_VALUE_NOT_FIXED: Kind = Kind {
    id: "test.value_not_fixed",
    unit: Unit::Place,
    rule: "A value in a test is written out: a literal, an enum value, or a list or shape of them, reading nothing of the program.",
    fix: "Write the value out: a literal, an enum value, or a list or shape of them.",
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
  given who.plan = plan
  event started
  expect ended
"), "main.test", "plan", 1, Stage::Checking),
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
  given who.plan = \"free\"
  event started
  expect ended
"),
};
