#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 147;

/// PROPOSED: a role on a tag that does not take it (UNIV-6816).
pub const ROLE_TAG: Kind = Kind {
    id: "role.tag",
    unit: Unit::Place,
    rule: "`role=\"image\"`, `role=\"group\"`, `role=\"radiogroup\"` and `role=\"button\"` go on a container, a `box`, `column`, `row` or `stack`; `role=\"radio\"` goes on a `button`. A role worked out as the view runs goes only where each role it may be goes.",
    fix: "Put the role on the container it says what is, or on a `button` for `radio`.",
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
      text \"Plans\" role=\"group\"
      button press=close
        text \"Close\"
"), "\"group\"", 0, Stage::Checking),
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
    column role=\"group\" label=\"Plans\"
      text \"Plans\"
      button press=close
        text \"Close\"
"),
};
