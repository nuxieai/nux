#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 70;

/// What an `event server` runs, through what it calls, needs `ui` or `device`
/// without a finite `within <dur>` owed delivery window.
pub const EVENT_AWAY: Kind = Kind {
    id: "event.away",
    unit: Unit::Place,
    rule: "An `event server` can arrive while the person is away, so its action cannot need `ui` or `client` unless the `on` line declares a finite `within <dur>` delivery window.",
    fix: "Add `needs ui  within <dur>` (and optional `else <fallback>`) on the `on` line, or set state and present from a `change(...)` task.",
    wrong: wrong(main!("\
routes nav
  sorry \"/\"

event server refunded()

component App
  on refunded
    begin
  action begin
    nav = push(nav, path(\"sorry\"))
  view
    for e in stack(nav) key=e.id
      Sorry

component Sorry
  view
    column
      text \"Your refund is on its way\"
"), "begin", 0, Stage::Checking),
    right: main!("\
routes nav
  sorry \"/\"

event server refunded()

component App
  on refunded  needs ui  within 3d
    begin
  action begin
    nav = push(nav, path(\"sorry\"))
  view
    for e in stack(nav) key=e.id
      Sorry

component Sorry
  view
    column
      text \"Your refund is on its way\"
"),
};
