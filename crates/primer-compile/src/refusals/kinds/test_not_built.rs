#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 106;
pub(crate) const WRITTEN: &[&str] = &["TagStep", "RowStep"];

/// PROPOSED: no document has an id for a step of a test that names what
/// is not one element: a use of a component whose view starts with an
/// `if`, or each row of a `for`. What a call was handed is checked with
/// `expect called` (UNIV-6494).
pub const TEST_NOT_BUILT: Kind = Kind {
    id: "test.not_built",
    unit: Unit::Place,
    rule: "A test step acts on one element: never a non-drawable tag, and never a `for` row without `key=...` to pick which row.",
    fix: "Add `key=...` to pick one row of the `for` loop, or name a drawable element outside it.",
    wrong: wrong_in(tested!("\
shape Plan
  id: string
  title: string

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
      Home(close=leave, plans=[Plan(id=\"y\", title=\"Yearly\"), Plan(id=\"m\", title=\"Monthly\")])

component Home
  props
    close: action
    plans: Plan[]
  view
    column
      for plan in plans key=plan.id
        Row(title=plan.title, choose=close) id=\"row\"
      button id=\"close\" press=close
        text \"Close\"

component Row
  props
    title: string
    choose: action
  view
    button press=choose
      text title
", "\
test \"a tap on a row closes\"
  event started
  tap \"row\"
  expect ended
"), "main.test", "\"row\"", 0, Stage::Checking),
    right: tested!("\
shape Plan
  id: string
  title: string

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
      Home(close=leave, plans=[Plan(id=\"y\", title=\"Yearly\"), Plan(id=\"m\", title=\"Monthly\")])

component Home
  props
    close: action
    plans: Plan[]
  view
    column
      for plan in plans key=plan.id
        Row(title=plan.title, choose=close) id=\"row\"
      button id=\"close\" press=close
        text \"Close\"

component Row
  props
    title: string
    choose: action
  view
    button press=choose
      text title
", "\
test \"a tap on a row closes\"
  event started
  tap \"row\" key=\"y\"
  expect ended
"),
};
