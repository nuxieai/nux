#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 468;

/// A parameter on an `event web` declaration whose type is not `option<string>`.
pub const EVENT_WEB_PARAMETER: Kind = Kind {
    id: "event.web.parameter",
    unit: Unit::Place,
    rule: "Every parameter on an `event web` declaration must have type `option<string>` so hosted URLs are always zero-arg callable.",
    fix: "Change the parameter type to `option<string>`.",
    wrong: wrong(
        main!("\
routes nav
  landing \"/\"  surface=\"web\"

event web landed(utm_source: string)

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
        "string",
        0,
        Stage::Checking,
    ),
    right: main!("\
routes nav
  landing \"/\"  surface=\"web\"

event web landed(utm_source: option<string>)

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
