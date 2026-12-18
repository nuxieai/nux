#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 456;

/// `env(width)` or `env(height)` read inside a `derive`.
pub const SIZE_IN_DERIVE: Kind = Kind {
    id: "size.in_derive",
    unit: Unit::Place,
    rule: "`env(width)` and `env(height)` depend on where a component is shown, so a `derive` cannot read them. Read them directly in a view expression or style length instead.",
    fix: "Move `env(width)` or `env(height)` out of the `derive` and read it directly in the `view`.",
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
  derive wide = env(width) > 600
  view
    column
      text \"Hi\"
"), "env(width)", 0, Stage::Checking),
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
      if env(width) > 600
        text \"Wide\"
      else
        text \"Hi\"
"),
};
