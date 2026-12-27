#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 254;
pub(crate) const WRITTEN: &[&str] = &["SentFieldUnknown", "SentWithinUnknown", "SentHandedUnknown", "SentFieldTwice", "SentNotMade"];

/// PROPOSED: `expect sent` or `expect not sent` naming a send the program
/// never makes, or comparing a field the send does not declare, or one
/// field twice.
pub const TEST_SENT: Kind = Kind {
    id: "test.sent",
    unit: Unit::Place,
    rule: "`expect sent` and `expect not sent` name a send with no answer type that a line of the program makes, and `expect sent` compares any of the parameters it declares, each by its name and once: `expect sent exposed name=\"headline\"`.",
    fix: "Compare each parameter the send declares at most once, by its name, and name a send a line of the program makes.",
    wrong: wrong_in(tested!("\
event client started()

send shown(name: string)  needs server

component App
  on started
    leave
  action leave
    shown(name=\"intro\")
    exit
", "\
test \"it is counted\"
  event started
  expect sent shown title=\"intro\"
"), "main.test", "title", 0, Stage::Checking),
    right: tested!("\
event client started()

send shown(name: string)  needs server

component App
  on started
    leave
  action leave
    shown(name=\"intro\")
    exit
", "\
test \"it is counted\"
  event started
  expect sent shown name=\"intro\"
"),
};
