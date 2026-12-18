#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

/// A `video` with lines beneath it. Refused at its tag.
pub const VIDEO_CHILDREN: Kind = Kind {
    id: "video.children",
    unit: Unit::Place,
    rule: "A `video` holds nothing beneath it: it plays its file.",
    fix: "To lay something over a video, put the `video` and it in a `stack`.",
    wrong: wrong_with(MAIN_VIDEO_HOLDS, VIDEOS, "video", 0, Stage::Checking),
    right: MAIN_VIDEO_STACKED,
};

const MAIN_VIDEO_HOLDS: &[File] = main!("\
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
      video \"assets/intro.mp4\" width=320 height=180
        text \"Good evening\"
");

const MAIN_VIDEO_STACKED: &[File] = main!("\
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
      stack
        video \"assets/intro.mp4\" width=320 height=180
        text \"Good evening\"
");
