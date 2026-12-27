#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 246;

/// PROPOSED: `pending`, `failed` or `failure` handed anything but one
/// mutation of the root.
pub const PENDING_ARGUMENT: Kind = Kind {
    id: "pending.argument",
    unit: Unit::Place,
    rule: "`pending`, `failed` and `failure` each take one mutation of the root, or one resource of the root that asks a source, by its name: `pending(bought)` holds while a send into it is out, `failed(bought)` once the latest brought no answer, and `failure(bought)` says why. `current` takes one such resource: `current(taken)` holds while it shows an answer to the arguments it asks with now.",
    fix: "Hand it one mutation or resource of the root, by its name; hand `current` a resource.",
    wrong: wrong(main!("\
shape Pong
  ok: boolean

send ping(): Pong  needs device

component App
  mutation pong: Pong
  derive busy = pending()
"), "pending()", 0, Stage::Checking),
    right: main!("\
shape Pong
  ok: boolean

send ping(): Pong  needs device

component App
  mutation pong: Pong
  derive busy = pending(pong)
"),
};
