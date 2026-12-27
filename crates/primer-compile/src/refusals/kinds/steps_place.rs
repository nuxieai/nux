#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 256;

/// PROPOSED (UNIV-6819): lines beneath a send that is not a `send server`.
pub const STEPS_PLACE: Kind = Kind {
    id: "steps.place",
    unit: Unit::Place,
    rule: "Steps are written beneath a `send server` line at the top of a file: the work the server does when the send is made, or beneath a `source server` line whose steps make pictures with `nuxie/media`. A client-capability `send` (`needs device` / `needs ui`) runs on the phone, and any other `source` answers without changing anything, so neither takes steps.",
    fix: "Write the send as `send server`, keep a `source server` line's steps to making pictures with `nuxie/media`, or remove the lines beneath it.",
    wrong: wrong(main!("\
event client started()

shape Notice
  shown: boolean

send notify(kind: string): Notice  needs device
  Notice(shown=true)

component App
  mutation notice: Notice
  on started
    remind
  action remind
    send notice = notify(kind=\"reminder\")
"), "Notice(shown=true)", 0, Stage::Checking),
    right: main!("\
event client started()

shape Notice
  shown: boolean

send notify(kind: string): Notice  needs device

component App
  mutation notice: Notice
  on started
    remind
  action remind
    send notice = notify(kind=\"reminder\")
"),
};
