#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 71;

/// What an `event server` runs, through what it calls and the `then` of
/// each mutation it sends into, reads what only the person's device knows.
pub const EVENT_READS_DEVICE: Kind = Kind {
    id: "event.reads_device",
    unit: Unit::Place,
    rule: "An event the server receives is run on the server, and the server is never told what only her client knows: a `needs client` resource, such as `client`, or a read of a `needs client` source, such as `product`. What its `on` line runs reads none of these.",
    fix: "Set a state in the action, and read it where her device runs: `asked = true` in the action, `task check  when asked  needs ui` with `change(open)`, and `if not pro.owned` in `open`.",
    wrong: wrong(main!("\
use product from \"nux/store\"

routes nav
  home \"/\"

event server lapsed()

component App
  resource pro = product(ios=\"app.pro.yearly\", android=\"pro:yearly\")
  state asked = false
  on lapsed
    begin
  task check  when asked  needs ui
    change(open)
  action begin
    if not pro.owned
      asked = true
  action open
    asked = false
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
"), "pro.owned", 0, Stage::Checking),
    right: main!("\
use product from \"nux/store\"

routes nav
  home \"/\"

event server lapsed()

component App
  resource pro = product(ios=\"app.pro.yearly\", android=\"pro:yearly\")
  state asked = false
  on lapsed
    begin
  task check  when asked  needs ui
    change(open)
  action begin
    asked = true
  action open
    asked = false
    if not pro.owned
      nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
"),
};
