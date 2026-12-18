#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

/// A reactive `video` attribute (`volume=`, `playback-rate=`, `current-time=`,
/// `paused=`, `muted=`, `loop=`) given a literal outside its allowed range.
pub const VIDEO_VALUE: Kind = Kind {
    id: "video.value",
    unit: Unit::Place,
    rule: "`volume=` takes a number from `0` to `1`, `playback-rate=` takes a number from `0.25` to `4.0`, and `current-time=` takes a non-negative number of seconds.",
    fix: "Write a value within the allowed range.",
    wrong: wrong_with(MAIN_VIDEO_BAD_VOLUME, VIDEOS, "1.5", 0, Stage::Checking),
    right: MAIN_VIDEO_VOLUME,
};

const MAIN_VIDEO_BAD_VOLUME: &[File] = main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column
      video \"assets/intro.mp4\" volume=1.5 width=320 height=180
");

const MAIN_VIDEO_VOLUME: &[File] = main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column
      video \"assets/intro.mp4\" volume=0.8 width=320 height=180
");
