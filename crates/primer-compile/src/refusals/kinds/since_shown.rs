#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 250;

/// PROPOSED: what a route gives a component's prop reads the clock: a
/// length of time from `since`, or a comparison of one. A route's props are
/// worked out again only at a step that changes what they read, and the
/// machine wakes for no answer of theirs (`primer-plan`, `load_time`), so the
/// component would keep the reading of one moment.
pub const SINCE_SHOWN: Kind = Kind {
    id: "since.shown",
    unit: Unit::Place,
    rule: "What a row of the stack gives a component is worked out as it is shown, not again as time passes, so it reads no `since`, and no `derive` that is a length of time from one, compared or not. A `derive` of the root that compares one with a fixed length is read again when its answer changes, and may be handed on.",
    fix: "Compare it in a `derive` of the root, as in `derive long_away = away >= 3d`, and hand the component that, or decide in a task or an action and hand it a state.",
    wrong: wrong(main!("\
use away from \"nuxie/person\"

routes nav
  welcome \"/\"

event client started()

component App
  on started
    show

  action show
    nav = push(nav, path(\"welcome\"))

  view
    for e in stack(nav) key=e.id
      Welcome(long=away >= 3d)  presentation=\"sheet\" swipe=none

component Welcome
  props
    long: boolean
"), "away >= 3d", 0, Stage::Writing),
    right: main!("\
use away from \"nuxie/person\"

routes nav
  welcome \"/\"

event client started()

component App
  derive long_away = away >= 3d

  on started
    show

  action show
    nav = push(nav, path(\"welcome\"))

  view
    for e in stack(nav) key=e.id
      Welcome(long=long_away)  presentation=\"sheet\" swipe=none

component Welcome
  props
    long: boolean
"),
};
