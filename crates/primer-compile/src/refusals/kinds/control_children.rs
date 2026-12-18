#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 455;

/// A `toggle`, `slider`, or `option` holds children, an `option` sits outside
/// a `select`, or a `select` holds something other than `option` (or `if`/`match`/`for` of `option`s).
pub const CONTROL_CHILDREN: Kind = Kind {
    id: "control.children",
    unit: Unit::Place,
    rule: "A `toggle`, `slider` or `option` holds no children; a `select` holds only `option` elements (directly or inside `if`, `match` or `for`); and an `option` goes only inside a `select`.",
    fix: "Place `option` elements inside a `select` and remove children from leaf controls.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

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
      option \"A\" value=\"a\"
"), "option", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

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
  state chosen = \"a\"
  view
    column
      select id=\"pick\" value=chosen label=\"Choice\"
        option \"A\" value=\"a\"
"),
};
