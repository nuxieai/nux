#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 523;

pub const VIEW_SLOT_TWICE: Kind = Kind {
    id: "view.slot_twice",
    unit: Unit::Place,
    rule: "Each named `slot <name>` may be supplied at most once beneath a single component use.",
    fix: "Combine both blocks into one `slot <name>` block, or remove the duplicate.",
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

component Card
  slot leading
  view
    row
      children leading

component Home
  view
    Card
      slot leading
        text \"A\"
      slot leading
        text \"B\"
"), "slot leading", 2, Stage::Checking),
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

component Card
  slot leading
  view
    row
      children leading

component Home
  view
    Card
      slot leading
        text \"A\"
        text \"B\"
"),
};
