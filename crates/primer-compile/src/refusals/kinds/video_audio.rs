#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

/// `audio=` on a `video` given anything other than `"ambient"`, `"duck"` or
/// `"exclusive"` written out in quotes.
pub const VIDEO_AUDIO: Kind = Kind {
    id: "video.audio",
    unit: Unit::Place,
    rule: "`audio=` on a `video` is fixed when the plan is made: it takes `\"ambient\"`, `\"duck\"` or `\"exclusive\"` in quotes, defaulting to `\"ambient\"`.",
    fix: "Write `audio=\"ambient\"`, `audio=\"duck\"` or `audio=\"exclusive\"`, or leave `audio=` out.",
    wrong: wrong_with(MAIN_VIDEO_BAD_AUDIO, VIDEOS, "\"loud\"", 0, Stage::Checking),
    right: MAIN_VIDEO_AUDIO,
};

const MAIN_VIDEO_BAD_AUDIO: &[File] = main!("\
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
      video \"assets/intro.mp4\" audio=\"loud\" width=320 height=180
");

const MAIN_VIDEO_AUDIO: &[File] = main!("\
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
      video \"assets/intro.mp4\" audio=\"duck\" width=320 height=180
");
