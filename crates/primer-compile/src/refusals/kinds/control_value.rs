#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 454;

/// A `toggle`, `slider`, `select`, or `option` is missing its required value
/// attribute (`checked=` or `value=`), gives it the wrong type, or gives an
/// invalid `min`/`max`/`step` range on a `slider`.
pub const CONTROL_VALUE: Kind = Kind {
    id: "control.value",
    unit: Unit::Place,
    rule: "A `toggle` needs `checked=` (`boolean`), a `slider` needs `value=` (`number`) with `min < max` and positive `step`, and a `select` or `option` needs `value=` (`string`).",
    fix: "Give the control its required attribute with a valid value.",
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
  state vol = 50
  action set_vol(v: number)
    vol = v
  view
    column
      slider id=\"vol\" min=100 max=0 value=vol change=set_vol label=\"Volume\"
"), "max", 0, Stage::Checking),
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
  state vol = 50
  action set_vol(v: number)
    vol = v
  view
    column
      slider id=\"vol\" min=0 max=100 value=vol change=set_vol label=\"Volume\"
"),
};
