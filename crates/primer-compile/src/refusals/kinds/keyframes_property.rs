#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 348;

pub const KEYFRAMES_PROPERTY: Kind = Kind {
    id: "keyframes.property",
    unit: Unit::Place,
    rule: "A frame keys Nux's keyable look properties (one side at a time for padding and margin) and, on an `svg` part, SVG paint, transform and path properties. The accepted names are listed in `references/motion.md` (`nux explain motion`) and `references/svg.md` (`nux explain svg`).",
    fix: "Key a property a frame accepts and write any other property on the element; `nux explain motion` names `references/motion.md`, which lists them (`nux explain svg` for `svg` parts).",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

keyframes rise
  0ms opacity=0 transform=\"translateY(4px)\"
  300ms opacity=1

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
      text \"Welcome\" animation=\"rise\"
      button press=close
        text \"Close\"
"), "transform", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

keyframes rise
  0ms opacity=0 padding-top=4
  300ms opacity=1 padding-top=0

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
      text \"Welcome\" animation=\"rise\"
      button press=close
        text \"Close\"
"),
};
