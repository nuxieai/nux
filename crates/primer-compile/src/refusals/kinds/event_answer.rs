#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 69;

/// An `event` with an answer type, or lines beneath it.
pub const EVENT_ANSWER: Kind = Kind {
    id: "event.answer",
    unit: Unit::Place,
    rule: "An event has values and no answer, and nothing is written beneath it.",
    fix: "End the line at its parameters: `event client signed_up(plan: string)`.",
    wrong: wrong(main!("\
event client signed_up(plan: string): string

component App
  state chosen = \"\"
  on signed_up
    begin
  action begin(plan: string)
    chosen = plan
"), "string", 1, Stage::Checking),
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
