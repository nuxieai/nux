#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 498;

/// An `action` with an explicit `needs` clause uses a capability not listed in
/// that clause.
pub const ACTION_NEEDS: Kind = Kind {
    id: "action.needs",
    unit: Unit::Place,
    rule: "When an `action` writes an explicit `needs` clause, every capability its body uses must be listed in that clause.",
    fix: "Add the missing capabilities to the action's `needs` clause, or omit `needs` on internal actions to infer them automatically.",
    wrong: wrong(
        main!("\
use track from \"nuxie/person\"

routes nav
  home \"/\"

component App
  action show  needs server
    track(\"seen\")
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
"),
        "show",
        0,
        Stage::Checking,
    ),
    right: main!("\
use track from \"nuxie/person\"

routes nav
  home \"/\"

component App
  action show  needs ui, server
    track(\"seen\")
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
"),
};
