#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 514;
pub(crate) const WRITTEN: &[&str] = &["QualifiedInTake"];

/// `in "..."` or `key=...` selector written inside a `take` recording.
pub const TEST_QUALIFIED_IN_TAKE: Kind = Kind {
    id: "test.qualified_in_take",
    unit: Unit::Place,
    rule: "`in \"<scope>\"` and `key=...` selectors are supported in `test` blocks, not in `take` recordings.",
    fix: "Use a unique bare element `id` in `take`, or move the `in`/`key=` assertion into a `test` block.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    open
  action open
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
      Card(close=close) id=\"main\"

component Card
  props
    close: action
  view
    button id=\"close\" press=close
      text \"Close\"

take walk
  event started
  tap \"close\" in \"main\"
"), "\"main\"", 1, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    open
  action open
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
      Card(close=close) id=\"main\"

component Card
  props
    close: action
  view
    button id=\"close\" press=close
      text \"Close\"

take walk
  event started
  tap \"close\"
"),
};
