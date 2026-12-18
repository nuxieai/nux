#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 154;

/// PROPOSED: no document has an id for files that bring names in from each
/// other in a circle, of any length, a file that brings in from itself
/// among them (UNIV-6445, PROVISIONAL).
pub const USE_CIRCLE: Kind = Kind {
    id: "use.circle",
    unit: Unit::Place,
    rule: "Files never bring names in from each other in a circle, nor a file from itself: what two files share is declared in a third that brings nothing in from them.",
    fix: "Move what the files share into a file of its own that brings nothing in from them, and bring it in from there.",
    wrong: wrong_in(&[File { path: "main.pr", text: "\
use Pick from \"pick\"

shape Plan
  name: string

routes nav
  pick \"/\"

component App
  state plan = Plan(name=\"annual\")
  view
    for e in stack(nav) key=e.id
      Pick(selected=plan)
" }, File { path: "pick.pr", text: "\
use Plan from \"main\"

component Pick
  props
    selected: Plan
" }], "pick", "\"main\"", 0, Stage::Checking),
    right: &[File { path: "main.pr", text: "\
use Pick from \"pick\"
use Plan from \"plans\"

routes nav
  pick \"/\"

component App
  state plan = Plan(name=\"annual\")
  view
    for e in stack(nav) key=e.id
      Pick(selected=plan)
" }, File { path: "pick.pr", text: "\
use Plan from \"plans\"

component Pick
  props
    selected: Plan
" }, File { path: "plans.pr", text: "\
shape Plan
  name: string
" }],
};
