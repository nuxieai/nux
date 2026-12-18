#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

/// `autoplay` on a `video` given anything but `true` or `false` written out.
pub const VIDEO_FLAG: Kind = Kind {
    id: "video.flag",
    unit: Unit::Place,
    rule: "`autoplay` on a `video` is fixed when the plan is made: it takes `true` or `false`. Use `paused=` for reactive playback state.",
    fix: "Write `true` or `false` for `autoplay=`, or use `paused=` for reactive state.",
    wrong: wrong_with(MAIN_VIDEO_FLAG_VALUE, VIDEOS, "playing", 1, Stage::Checking),
    right: MAIN_VIDEO_FLAGS,
};

const MAIN_VIDEO_FLAG_VALUE: &[File] = main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  state playing = true
  view
    column
      video \"assets/intro.mp4\" autoplay=playing width=320 height=180
");

const MAIN_VIDEO_FLAGS: &[File] = main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    column
      video \"assets/intro.mp4\" autoplay=true muted=true loop=true width=320 height=180
");
