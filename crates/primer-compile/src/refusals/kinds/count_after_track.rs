#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 176;

/// PROPOSED: a read of `nuxie/person`'s `count` ([`crate::library::COUNT`])
/// in the root, read on a path through an action after a `track` of the
/// name it counts, both written out: in a line above it, in a branch of an
/// `if` above it, or in an action it runs above it. A count read holds the
/// number from before the action ran. A `track` and a read on two sides of
/// one `if` never run together, and are not refused.
pub const COUNT_AFTER_TRACK: Kind = Kind {
    id: "count.after_track",
    unit: Unit::Place,
    rule: "A count read in the root holds the number from before the action ran, so a `track` written earlier in the same action is not in it.",
    fix: "Read it first, then track: `if shown < 3`, with `track(\"offer_shown\")` beneath it.",
    wrong: wrong(main!("\
use app_opened from \"nux/app\"
use count, track from \"nuxie/person\"

component App
  resource shown = count(\"offer_shown\")
  state offered = false
  on app_opened
    show_offer
  action show_offer
    track(\"offer_shown\")
    if shown < 3
      offered = true
"), "shown", 3, Stage::Checking),
    right: main!("\
use app_opened from \"nux/app\"
use count, track from \"nuxie/person\"

component App
  resource shown = count(\"offer_shown\")
  state offered = false
  on app_opened
    show_offer
  action show_offer
    if shown < 3
      track(\"offer_shown\")
      offered = true
"),
};
