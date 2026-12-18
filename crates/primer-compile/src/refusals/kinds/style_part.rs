#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 139;

/// A part of a style other than `:disabled`, `:checked`, `:active` and `::placeholder`.
pub const STYLE_PART: Kind = Kind {
    id: "style.part",
    unit: Unit::Place,
    rule: "A style holds four parts, each on a line of its own with its attributes beneath it: `:disabled` and `:checked` give its element's look while that element's `disabled` or `checked` is true, `:active` gives a pressable element's look while pressed, and `::placeholder` gives an `input`'s placeholder its color. While both `disabled` and `checked` are true, `:disabled` gives the look.",
    fix: "Write the look while disabled under `:disabled`, the look while chosen under `:checked`, the look while pressed under `:active`, a placeholder's color under `::placeholder`, or leave the part out.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

style Card
  padding=16
  :pressed
    background-color=#232c30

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
    column class=Card
      button press=close
        text \"Close\"
"), ":pressed", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

style Card
  padding=16
  :disabled
    background-color=#232c30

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
    column class=Card
      button press=close
        text \"Close\"
"),
};
