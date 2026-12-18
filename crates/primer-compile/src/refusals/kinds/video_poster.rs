#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

/// A `video`'s `poster=` given anything other than quoted text or a `string`
/// address (such as a `Video`/`Picture` record, a non-string value, or a template).
pub const VIDEO_POSTER: Kind = Kind {
    id: "video.poster",
    unit: Unit::Place,
    rule: "A `video`'s `poster=` names a picture file in the Experience's folder in quotes (`poster=\"assets/intro.jpg\"`), a generated address (`poster=intro.poster` or `poster=still.address`), or a `string` address.",
    fix: "Write a picture path in quotes, pass `.poster` or `.address`, pass a `string` address, or leave `poster=` out.",
    wrong: wrong_with(MAIN_VIDEO_POSTER_VALUE, VIDEOS, "count", 1, Stage::Checking),
    right: MAIN_VIDEO_POSTER,
};

const MAIN_VIDEO_POSTER_VALUE: &[File] = main!("\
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
      video \"assets/intro.mp4\" poster=count width=320 height=180
");

const MAIN_VIDEO_POSTER: &[File] = main!("\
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
      video \"assets/intro.mp4\" poster=\"assets/intro.jpg\" width=320 height=180
");
