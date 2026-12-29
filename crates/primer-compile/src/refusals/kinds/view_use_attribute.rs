#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 103;
pub(crate) const WRITTEN: &[&str] = &["UseAttribute"];

/// PROPOSED: no document has an id for an attribute on a use of a
/// component that is neither its prop, `id`, nor where it is placed. The
/// card gives a use `id`, a pin or a style property where the component
/// has no prop of that name; the build plan (section 4) holds the style
/// properties to those that place it.
pub const VIEW_USE_ATTRIBUTE: Kind = Kind {
    id: "view.use_attribute",
    unit: Unit::Place,
    rule: "A use of a component takes its props, `id`, placement and root look properties, and a non-colliding root `press=`. Structural, class, swipe, and screen-reader attributes (`class`, `label`, `role`, `disabled`, `swiperight`) belong inside the component.",
    fix: "Hand it in as a prop: declare it in the component's `props`, give it where the component is used, and read it in the component's view.",
    wrong: wrong(main!("\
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
      Badge(title=\"New\") label=\"New badge\"

component Badge
  props
    title: string
  view
    text title
"), "label", 0, Stage::Checking),
    right: main!("\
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
      Badge(title=\"New\", hint=\"New badge\")

component Badge
  props
    title: string
    hint: string
  view
    text title label=hint
"),
};
