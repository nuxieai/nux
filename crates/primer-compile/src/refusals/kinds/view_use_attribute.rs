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
    rule: "A use of a component takes its props, `id`, and where it is placed in what holds it: `width`, `height` and their limits, margins, `flex`, `align-self`, `aspect-ratio` and the pins `top`, `right`, `bottom` and `left`. How it looks, and what it is to a screen reader, is the component's own.",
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
      Badge(label=\"New\") font-size=20

component Badge
  props
    label: string
  view
    text label
"), "font-size", 0, Stage::Checking),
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
      Badge(label=\"New\", size=20)

component Badge
  props
    label: string
    size: number
  view
    text label font-size=size
"),
};
