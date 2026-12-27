#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 256;

/// PROPOSED (UNIV-6819): lines beneath a send that does not declare `needs server`.
pub const STEPS_PLACE: Kind = Kind {
    id: "steps.place",
    unit: Unit::Place,
    rule: "Steps are written beneath a `send` with `needs server` at the top of a file, or a `source` with `needs server` whose steps make pictures with `nuxie/media`. Client sends (`needs client` / `needs ui`) and non-media sources take no steps.",
    fix: "Declare `needs server` on a `send` with steps, keep a `source` with steps to making pictures with `nuxie/media`, or remove the lines beneath it.",
    wrong: wrong(main!("\
event client started()

shape Notice
  shown: boolean

send notify(kind: string): Notice  needs client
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

send notify(kind: string): Notice  needs client

component App
  mutation notice: Notice
  on started
    remind
  action remind
    send notice = notify(kind=\"reminder\")
"),
};
