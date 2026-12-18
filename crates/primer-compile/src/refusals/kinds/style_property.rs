#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 137;
pub(crate) const WRITTEN: &[&str] = &["OverflowAxis"];

/// PROPOSED: the language reads style properties a view's look is not yet written with; each is refused by name (views plan, slice 2).
pub const STYLE_PROPERTY: Kind = Kind {
    id: "style.property",
    unit: Unit::Place,
    rule: "A view's look takes Nux's CSS-named layout, box, border, paint, transform and text properties, not every property CSS has. The accepted names are listed in `references/look.md` (`nux explain look`).",
    fix: "Write the look with properties Nux accepts; `nux explain look` names `references/look.md`, which lists them (for a border, use `border-width`, `border-style` and `border-color`; for a background, `background-color` and `background-image`).",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

style Card
  padding=16 z-index=1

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
"), "z-index", 0, Stage::Checking),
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
