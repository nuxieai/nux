#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 510;
pub(crate) const WRITTEN: &[&str] = &["AmbiguousId"];

/// Multiple elements on the same presented screen share the targeted `id`
/// (for example inside two uses of the same child component).
pub const TEST_AMBIGUOUS_ID: Kind = Kind {
    id: "test.ambiguous_id",
    unit: Unit::Place,
    rule: "A test step must identify one element on the screen on top; when repeated components share an `id`, disambiguate with `in \"<scope>\"`.",
    fix: "Give each enclosing component use an `id=\"...\"` and narrow the step with `in \"<scope>\"`.",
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
      PlanCard(title=\"Monthly\", pick=pick) id=\"monthly\"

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
test \"ambiguous buy button\"
  event started
  tap \"buy\"
  expect ended
"), "main.test", "\"buy\"", 0, Stage::Checking),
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
      PlanCard(title=\"Monthly\", pick=pick) id=\"monthly\"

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
test \"scoped buy button\"
  event started
  tap \"buy\" in \"annual\"
  expect ended
"),
};
