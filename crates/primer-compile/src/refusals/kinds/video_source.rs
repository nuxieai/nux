#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

/// A `video` whose content is neither quoted text nor a `string` address
/// (such as a `Video` record itself, a non-string value, a template, or
/// nothing). Refused at the content, or at the tag when it has none.
pub const VIDEO_SOURCE: Kind = Kind {
    id: "video.source",
    unit: Unit::Place,
    rule: "A `video` shows a file in the Experience's folder named in quotes (`video \"assets/intro.mp4\"`), a generated video's `.address` (`video intro.address`), or a `string` address.",
    fix: "Name a video file in the folder in quotes, pass a generated video's `.address`, or pass a `string` address.",
    wrong: wrong_with(MAIN_VIDEO_VALUE, VIDEOS, "count", 1, Stage::Checking),
    right: MAIN_VIDEO,
};

const MAIN_VIDEO: &[File] = main!("\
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
");

const MAIN_VIDEO_VALUE: &[File] = main!("\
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
  state count = 3
  view
    column
      video count width=320 height=180
");
