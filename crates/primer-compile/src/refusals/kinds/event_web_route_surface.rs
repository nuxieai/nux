#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 469;

/// An action directly invoked by `event web` pushing or opening a default-surface route.
pub const EVENT_WEB_ROUTE_SURFACE: Kind = Kind {
    id: "event.web.route_surface",
    unit: Unit::Place,
    rule: "Actions directly invoked by `event web` may only initially push or open routes marked `surface=\"web\"`.",
    fix: "Mark the initial route with `surface=\"web\"` in `routes`, or push a `surface=\"web\"` route first.",
    wrong: wrong(
        main!("\
routes nav
  welcome \"/\"

event web landed()

component App
  on landed
    start
  action start
    nav = push(nav, path(\"welcome\"))
  view
    for e in stack(nav) key=e.id
      Welcome

component Welcome
  view
    text \"Hi\"
"),
        "path(\"welcome\")",
        0,
        Stage::Checking,
    ),
    right: main!("\
routes nav
  welcome \"/\"  surface=\"web\"

event web landed()

component App
  on landed
    start
  action start
    nav = push(nav, path(\"welcome\"))
  view
    for e in stack(nav) key=e.id
      Welcome

component Welcome
  view
    text \"Hi\"
"),
};
