#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 467;

/// More than one `event web` heard by `on` in the same Experience.
pub const EVENT_WEB_MULTIPLE: Kind = Kind {
    id: "event.web.multiple",
    unit: Unit::Place,
    rule: "An Experience may hear at most one `event web` on an `on` line.",
    fix: "Keep a single `event web` entry hearing for hosted web URL entry and remove the extra `on` line.",
    wrong: wrong(
        main!("\
routes nav
  landing \"/\"  surface=\"web\"

event web landed()
event web promo()

component App
  on landed
    start
  on promo
    start
  action start
    nav = push(nav, path(\"landing\"))
  view
    for e in stack(nav) key=e.id
      Landing

component Landing
  view
    text \"Hi\"
"),
        "on promo",
        0,
        Stage::Checking,
    ),
    right: main!("\
routes nav
  landing \"/\"  surface=\"web\"

event web landed()

component App
  on landed
    start
  action start
    nav = push(nav, path(\"landing\"))
  view
    for e in stack(nav) key=e.id
      Landing

component Landing
  view
    text \"Hi\"
"),
};
