#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 82;
pub(crate) const WRITTEN: &[&str] = &["PersistMissing", "PersistMissingSetAbove", "PersistMissingEntry", "PersistMissingEntrySetAbove"];

/// A root state with no `persist`, which nothing saves, read by an action
/// that can run after the state went back to its starting value: a task's
/// action, or a starting action of an Experience that stays alive while
/// no component is showing.
pub const PERSIST_MISSING: Kind = Kind {
    id: "persist.missing",
    unit: Unit::Place,
    rule: "State with no `persist` goes back to its starting value when the Experience leaves the person's device. An action that can run after that reads only saved state: state marked `persist`, or state a task's `when` reads.",
    fix: "Write `persist` last on the state's line: `state liked = false  persist`. To start over each time, keep `persist` and set the state back in the action that closes the component.",
    wrong: wrong(main!("\
event client answered()

component App
  state liked = false
  state asked = false
  on answered
    yes
  action yes
    liked = true
    asked = true
  task later  when asked
    after(1h, show)
  action show
    asked = false
    if liked
      exit
"), "liked", 2, Stage::Writing),
    right: main!("\
event client answered()

component App
  state liked = false  persist
  state asked = false
  on answered
    yes
  action yes
    liked = true
    asked = true
  task later  when asked
    after(1h, show)
  action show
    asked = false
    if liked
      exit
"),
};
