#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 513;
pub(crate) const WRITTEN: &[&str] = &["KeyTypeMismatch"];

/// `key=...` count or literal type does not match the enclosing `for` loop's `key=` expression.
pub const TEST_KEY_TYPE_MISMATCH: Kind = Kind {
    id: "test.key_type_mismatch",
    unit: Unit::Place,
    rule: "Each literal in a test step's `key=...` must match the count and type (`string`, `enum`, `number`, `boolean`, or `duration`) of the enclosing `for` loop's `key=`.",
    fix: "Write one key literal per enclosing `for` loop matching its `key=` type (for example `key=\"y\"` for a `string` key or `key=1` for a `number` key).",
    wrong: wrong_in(tested!("\
shape Item
  id: number
  label: string

routes nav
  home \"/\"

event client started()

component App
  on started
    open
  action open
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave, items=[Item(id=1, label=\"One\")])

component Home
  props
    close: action
    items: Item[]
  view
    column
      for item in items key=item.id
        button id=\"pick\" press=close
          text item.label
", "\
test \"wrong key type\"
  event started
  tap \"pick\" key=\"1\"
  expect ended
"), "main.test", "\"1\"", 0, Stage::Checking),
    right: tested!("\
shape Item
  id: number
  label: string

routes nav
  home \"/\"

event client started()

component App
  on started
    open
  action open
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave, items=[Item(id=1, label=\"One\")])

component Home
  props
    close: action
    items: Item[]
  view
    column
      for item in items key=item.id
        button id=\"pick\" press=close
          text item.label
", "\
test \"right key type\"
  event started
  tap \"pick\" key=1
  expect ended
"),
};
