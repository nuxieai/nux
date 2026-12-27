#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 459;

/// An animator condition or weight reads outside the component's own props, state, or local derives.
pub const ANIMATOR_READS_OUTSIDE: Kind = Kind {
    id: "animator.reads_outside",
    unit: Unit::Place,
    rule: "An `animator`'s `when=`, `blend by=`, `mix` weight, and `layer mix=` expressions may read only the component's own props, state, and local derives, never host resources, facts, `app.open`, `since()`, or `env()`.",
    fix: "Pass the value in as a prop on this component and read the prop in the `animator`.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()
resource vip: boolean  needs server

keyframes idle_kf
  \"card\"
    0% opacity=0.7
    100% opacity=0.7

keyframes active_kf
  \"card\"
    0% opacity=1
    100% opacity=1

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
  animator
    layer main
      entry
        to idle
      state idle animation=\"idle_kf 200ms\"
        to active when=vip
      state active animation=\"active_kf 200ms\"
  view
    column
      box id=\"card\"
        text \"Hi\"
"), "vip", 1, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()
resource vip: boolean  needs server

keyframes idle_kf
  \"card\"
    0% opacity=0.7
    100% opacity=0.7

keyframes active_kf
  \"card\"
    0% opacity=1
    100% opacity=1

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave, is_vip=vip)

component Home
  props
    close: action
    is_vip: boolean
  animator
    layer main
      entry
        to idle
      state idle animation=\"idle_kf 200ms\"
        to active when=is_vip
      state active animation=\"active_kf 200ms\"
  view
    column
      box id=\"card\"
        text \"Hi\"
"),
};
