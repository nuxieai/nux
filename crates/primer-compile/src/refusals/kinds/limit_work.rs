#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 225;
pub(crate) const WHOLE_FILE: bool = true;
pub(crate) const WRITTEN: &[&str] = &["SvgDashesWork"];

/// PROPOSED: a program whose checking or whose plan needs more work than its
/// size gives it ([`crate::limits::WORK_PER_BYTE`]). Refused about the root
/// file, alone.
pub const LIMIT_WORK: Kind = Kind {
    id: "limit.work",
    unit: Unit::Compile,
    rule: "Checking a program and writing its plan take work in step with its size: what grows as the product of two counts (rows of the stack times props, a shape's fields times the values written of it, a value read twice by each of a chain of others) is held to the work the program's size gives it.",
    fix: "Make what multiplies smaller: fewer props or fields for each row or literal, or values that read each other fewer times.",
    wrong: wrong(main!("\
derive f0 = 1
derive f1 = f0 + f0
derive f2 = f1 + f1
derive f3 = f2 + f2
derive f4 = f3 + f3
derive f5 = f4 + f4
derive f6 = f5 + f5
derive f7 = f6 + f6
derive f8 = f7 + f7
derive f9 = f8 + f8
derive f10 = f9 + f9
derive f11 = f10 + f10
derive f12 = f11 + f11
derive f13 = f12 + f12
derive f14 = f13 + f13
derive f15 = f14 + f14
derive f16 = f15 + f15
derive f17 = f16 + f16
derive f18 = f17 + f17
derive f19 = f18 + f18
derive f20 = f19 + f19
derive f21 = f20 + f20
derive f22 = f21 + f21
derive f23 = f22 + f22
derive f24 = f23 + f23

routes nav
  home \"/home\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column
      if f24 > 0
        text \"Many\"
"), "f0", 2, Stage::Writing),
    right: main!("\
derive f0 = 1
derive f1 = f0 + f0
derive f2 = f1 + f1
derive f3 = f2 + f2
derive f4 = f3 + f3
derive f5 = f4 + f4
derive f6 = f5 + f5
derive f7 = f6 + f6
derive f8 = f7 + f7
derive f9 = f8 + f8
derive f10 = f9 + f9
derive f11 = f10 + f10
derive f12 = f11 + f11
derive f13 = f12 + f12
derive f14 = f13 + f13
derive f15 = f14 + f14
derive f16 = f15 + f15
derive f17 = f16 + f16
derive f18 = f17 + f17
derive f19 = f18 + f18
derive f20 = f19 + f19
derive f21 = f20 + f20
derive f22 = f21 + f21
derive f23 = f22 + f22
derive f24 = f23 + f23

routes nav
  home \"/home\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column
      if f0 > 0
        text \"Many\"
"),
};
