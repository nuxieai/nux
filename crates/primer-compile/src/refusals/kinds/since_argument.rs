#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 247;
pub(crate) const WRITTEN: &[&str] = &["SinceForm", "SinceNotFact", "SinceCaseName", "SinceLength", "SinceType"];

/// PROPOSED: `since` handed anything but one moment or one fact.
pub const SINCE_ARGUMENT: Kind = Kind {
    id: "since.argument",
    unit: Unit::Place,
    rule: "`since` takes one value, unnamed: a moment, and gives how long ago it was, or a fact (`app.open`, a `derive` at the top of a file, a boolean `resource` the server answers), and gives how long ago it last became true, `none` while it never was.",
    fix: "Hand `since` one moment or one fact: `since(last_seen)`.",
    wrong: wrong(main!("\
component App
  derive gone = since()
"), "since()", 0, Stage::Checking),
    right: main!("\
use app from \"nux/app\"

component App
  derive gone = since(app.open)
"),
};
