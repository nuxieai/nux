#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 146;
pub(crate) const WRITTEN: &[&str] = &["ButtonUnnamed", "ButtonUnnamedUse"];

/// PROPOSED: a button with no words for a screen reader, which `label` gives.
pub const BUTTON_UNNAMED: Kind = Kind {
    id: "button.unnamed",
    unit: Unit::Place,
    rule: "A `button` has words a screen reader says: a `label` with words, or else what it shows, a `text` with words or an `image` or `symbol` with a `label` beneath it. A `button` inside it is named on its own, and its words do not name the one around it. Empty text, or only spaces, names nothing.",
    fix: "Give it `label=\"…\"`, give the `image` or `symbol` beneath it a `label`, or put a `text` with its words beneath it.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

style Card
  padding=16 background-color=#151c1f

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
"), "button", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

style Card
  padding=16 background-color=#151c1f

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
