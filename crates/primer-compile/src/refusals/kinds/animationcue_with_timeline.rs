#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 405;

pub const ANIMATIONCUE_WITH_TIMELINE: Kind = Kind {
    id: concat!(crate::animation_cue_word!(), ".with_timeline"),
    unit: Unit::Place,
    rule: concat!(
        "An animation driven by `animation-timeline=` follows scroll position instead of time, and `",
        crate::animation_cue_word!(),
        "=` needs an animation that plays on its own clock."
    ),
    fix: concat!(
        "Drop `animation-timeline=` (and any `animation-range=`) and give `animation=` a duration so the animation plays on its own clock, or remove `",
        crate::animation_cue_word!(),
        "=` and move the action elsewhere."
    ),
    wrong: wrong(
        main!(concat!(
            "\
routes nav
  home \"/\"

event client started()

keyframes shrink
  0% opacity=1
  50% opacity=0.7 ",
            crate::cue_word!(),
            "=\"halfway\"
  100% opacity=0.4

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
    column height=\"100%\"
      box animation=\"shrink linear\" animation-timeline=\"--plans\" ",
            crate::animation_cue_word!(),
            "=close
        text \"Choose a plan\"
      scroll flex=1 scroll-timeline=\"--plans y\"
        column
          text \"Annual\"
          button press=close
            text \"Close\"
"
        )),
        crate::animation_cue_word!(),
        0,
        Stage::Checking,
    ),
    right: main!(concat!(
        "\
routes nav
  home \"/\"

event client started()

keyframes shrink
  0% opacity=1
  50% opacity=0.7 ",
        crate::cue_word!(),
        "=\"halfway\"
  100% opacity=0.4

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
    column height=\"100%\"
      box animation=\"shrink 400ms linear\" ",
        crate::animation_cue_word!(),
        "=close
        text \"Choose a plan\"
      scroll flex=1 scroll-timeline=\"--plans y\"
        column
          text \"Annual\"
          button press=close
            text \"Close\"
"
    )),
};
