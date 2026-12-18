#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 157;

/// PROPOSED: a template that shows a boolean, a duration or a moment. A
/// plan shows text, numbers (a number by the machine's `number_text`,
/// PROVISIONAL, UNIV-6504) and an enum's value as its text; the words for
/// a boolean are the program's, and no rule writes a length of time or a
/// moment as text yet.
pub const TEMPLATE_NOT_TEXT: Kind = Kind {
    id: "template.not_text",
    unit: Unit::Place,
    rule: "A template shows text, numbers and enum values in its `${ }`. A boolean is turned into the words to show with a choice; a duration or a moment is shown through the number it is worked out from.",
    fix: "Show text, a number or an enum value: turn a boolean into the words to show with a choice, `${done ? \"yes\" : \"no\"}`, and show the number a duration or a moment is worked out from, held in a `state` of its own, such as `${minutes} minutes`.",
    wrong: wrong(main!("\
event client started()

component App
  state done = false
  state note = \"\"
  on started
    leave
  action leave
    note = `finished ${done}`
"), "done", 1, Stage::Writing),
    right: main!("\
event client started()

component App
  state done = false
  state note = \"\"
  on started
    leave
  action leave
    note = `finished ${done ? \"yes\" : \"no\"}`
"),
};
