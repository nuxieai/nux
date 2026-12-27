#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 255;
pub(crate) const WRITTEN: &[&str] = &["CalledParamUnknown", "CalledParamTwice", "CalledNotMade"];

/// PROPOSED: `expect called` or `expect not called` naming a send with an
/// answer type the program never sends, or comparing a parameter it does
/// not declare, or one parameter twice (UNIV-6494).
pub const TEST_CALLED: Kind = Kind {
    id: "test.called",
    unit: Unit::Place,
    rule: "`expect called` and `expect not called` name a send with an answer type that the program sends into a mutation, and `expect called` compares any of the parameters it declares, each by its name and once: `expect called redeem code=\"SPRING\"`.",
    fix: "Compare each parameter the send declares at most once, by its name, and name a send the program sends into a mutation.",
    wrong: wrong_in(tested!("\
event client started()

shape Notice
  shown: boolean

send notify(kind: string): Notice  needs client

component App
  mutation notice: Notice
  on started
    remind
  action remind
    send notice = notify(kind=\"reminder\")
", "\
test \"a reminder goes out\"
  event started
  expect called notify topic=\"reminder\"
"), "main.test", "topic", 0, Stage::Checking),
    right: tested!("\
event client started()

shape Notice
  shown: boolean

send notify(kind: string): Notice  needs client

component App
  mutation notice: Notice
  on started
    remind
  action remind
    send notice = notify(kind=\"reminder\")
", "\
test \"a reminder goes out\"
  event started
  expect called notify kind=\"reminder\"
"),
};
