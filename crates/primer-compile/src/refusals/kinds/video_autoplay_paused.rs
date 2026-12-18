#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

/// Both `autoplay=` and `paused=` written on the same `video`.
pub const VIDEO_AUTOPLAY_PAUSED: Kind = Kind {
    id: "video.autoplay_paused",
    unit: Unit::Place,
    rule: "`autoplay=` and `paused=` cannot both be written on the same `video`: when `paused=` is written, it owns both initial and live playback state.",
    fix: "Remove `autoplay=` when controlling playback with `paused=`, or remove `paused=` if you only need fixed initial playback.",
    wrong: wrong_with(MAIN_VIDEO_BOTH, VIDEOS, "paused", 0, Stage::Checking),
    right: MAIN_VIDEO_PAUSED,
};

const MAIN_VIDEO_BOTH: &[File] = main!("\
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
  state holding = true
  view
    column
      video \"assets/intro.mp4\" autoplay=true paused=holding width=320 height=180
");

const MAIN_VIDEO_PAUSED: &[File] = main!("\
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
  state holding = true
  view
    column
      video \"assets/intro.mp4\" paused=holding width=320 height=180
");
