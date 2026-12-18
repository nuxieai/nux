#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 65;
pub(crate) const READER: bool = true;

/// The line beneath an `on` line: not one action of the root, or one
/// whose parameters are not the first of the event's values.
pub const ON_ACTION: Kind = Kind {
    id: "on.action",
    unit: Unit::Place,
    rule: "Beneath an `on` line is one action of the root, alone or inside `once(...)`. It takes the event's values in order: all of them, the first few, or none.",
    fix: "Name an action of the root beneath it, `begin`, and give that action the event's parameters with the same types: `action begin(plan: string)`.",
    wrong: wrong(main!("\
event client signed_up(plan: string)

component App
  state chosen = 0
  on signed_up
    begin
  action begin(plan: number)
    chosen = plan
"), "begin", 0, Stage::Checking),
    right: main!("\
event client signed_up(plan: string)

component App
  state chosen = \"\"
  on signed_up
    begin
  action begin(plan: string)
    chosen = plan
"),
};
