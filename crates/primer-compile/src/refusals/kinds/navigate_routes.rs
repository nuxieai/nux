#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 332;

pub const NAVIGATE_ROUTES: Kind = Kind {
    id: "navigate.routes",
    unit: Unit::Place,
    rule: "`on navigate` hands its action a location, which only a root with a `routes` table can go to.",
    fix: "Write the `routes` table at the top of the root's file, or take out the `on navigate` line.",
    wrong: wrong(
        main!("use navigate from \"nux/app\"

event client started()

component App
  state seen = false
  on started
    begin
  on navigate
    follow
  action begin
    seen = true
    exit
  action follow(to: Location)
    exit
"),
        "on navigate",
        0,
        Stage::Checking,
    ),
    right: main!(navigate_root!("", navigate_hears!())),
};
