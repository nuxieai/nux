#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 228;

/// PROPOSED: one run of an action that could make more than the machine
/// takes in one run.
pub const LIMIT_PER_RUN: Kind = Kind {
    id: "limit.per_run",
    unit: Unit::Place,
    rule: "One run of an action makes at most 64 requests (changes to the router, `exit`, sends, a mutation cleared, and a resource refreshed), makes at most 256 sends with no answer type, presents at most 32 pages at once, and leaves at most 32 sends out or waiting in its mutations, each taken, after an `if`, at the most it holds on either path.",
    fix: "Split the work over actions that run apart.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    many
  action many
    let s1 = push(nav, path(\"home\"))
    let s2 = push(s1, path(\"home\"))
    let s3 = push(s2, path(\"home\"))
    let s4 = push(s3, path(\"home\"))
    let s5 = push(s4, path(\"home\"))
    let s6 = push(s5, path(\"home\"))
    let s7 = push(s6, path(\"home\"))
    let s8 = push(s7, path(\"home\"))
    let s9 = push(s8, path(\"home\"))
    let s10 = push(s9, path(\"home\"))
    let s11 = push(s10, path(\"home\"))
    let s12 = push(s11, path(\"home\"))
    let s13 = push(s12, path(\"home\"))
    let s14 = push(s13, path(\"home\"))
    let s15 = push(s14, path(\"home\"))
    let s16 = push(s15, path(\"home\"))
    let s17 = push(s16, path(\"home\"))
    let s18 = push(s17, path(\"home\"))
    let s19 = push(s18, path(\"home\"))
    let s20 = push(s19, path(\"home\"))
    let s21 = push(s20, path(\"home\"))
    let s22 = push(s21, path(\"home\"))
    let s23 = push(s22, path(\"home\"))
    let s24 = push(s23, path(\"home\"))
    let s25 = push(s24, path(\"home\"))
    let s26 = push(s25, path(\"home\"))
    let s27 = push(s26, path(\"home\"))
    let s28 = push(s27, path(\"home\"))
    let s29 = push(s28, path(\"home\"))
    let s30 = push(s29, path(\"home\"))
    let s31 = push(s30, path(\"home\"))
    let s32 = push(s31, path(\"home\"))
    nav = push(s32, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
"), "nav = push(s32, path(\"home\"))", 0, Stage::Writing),
    right: main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    many
  action many
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
"),
};
