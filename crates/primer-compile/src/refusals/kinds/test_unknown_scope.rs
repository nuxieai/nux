#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 511;
pub(crate) const WRITTEN: &[&str] = &["UnknownScope"];

/// `in "<scope>"` does not match any ancestor component `id` containing the
/// targeted element.
pub const TEST_UNKNOWN_SCOPE: Kind = Kind {
    id: "test.unknown_scope",
    unit: Unit::Place,
    rule: "Each `in \"<scope>\"` qualifier on a test step must match an enclosing component use's `id` around the targeted element.",
    fix: "Name an enclosing component use's `id`, or add `id=\"...\"` to the component use you want to target.",
    wrong: wrong_in(tested!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    open
  action open
    nav = push(nav, path(\"home\"))
  action pick
    exit
  view
    for e in stack(nav) key=e.id
      Home(pick=pick)

component Home
  props
    pick: action
  view
    column
      PlanCard(title=\"Yearly\", pick=pick) id=\"annual\"

component PlanCard
  props
    title: string
    pick: action
  view
    column
      text title
      button id=\"buy\" press=pick
        text \"Choose\"
", "\
test \"wrong scope\"
  event started
  tap \"buy\" in \"weekly\"
  expect ended
"), "main.test", "\"weekly\"", 0, Stage::Checking),
    right: tested!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    open
  action open
    nav = push(nav, path(\"home\"))
  action pick
    exit
  view
    for e in stack(nav) key=e.id
      Home(pick=pick)

component Home
  props
    pick: action
  view
    column
      PlanCard(title=\"Yearly\", pick=pick) id=\"annual\"

component PlanCard
  props
    title: string
    pick: action
  view
    column
      text title
      button id=\"buy\" press=pick
        text \"Choose\"
", "\
test \"right scope\"
  event started
  tap \"buy\" in \"annual\"
  expect ended
"),
};
