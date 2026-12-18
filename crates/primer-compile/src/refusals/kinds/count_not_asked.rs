#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 177;
pub(crate) const WRITTEN: &[&str] = &["CountWhen", "CountTransient", "CountAskedAgain", "CountWaiting"];

/// PROPOSED: a word that holds back, keeps, asks again or waits for an
/// ask, written of a read of `nuxie/person`'s `count`
/// ([`crate::library::COUNT`]): `when` and `transient` on the read,
/// `refresh` and `refreshes` of it, and `pending`, `failed`, `failure` and
/// `current` of it. Nothing asks a count: her device and the server each
/// keep the number as she tracks.
pub const COUNT_NOT_ASKED: Kind = Kind {
    id: "count.not_asked",
    unit: Unit::Place,
    rule: "A count is told to her device as she tracks and as the server counts. Nothing asks it, so it takes no `when`, `transient`, `refresh`, `refreshes`, `pending`, `failed`, `failure` or `current`.",
    fix: "Read the count itself, where it is needed.",
    wrong: wrong(main!("\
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
      refresh shown
      offered = true
"), "shown", 4, Stage::Checking),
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
