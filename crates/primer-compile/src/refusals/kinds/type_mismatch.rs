#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 9;
pub(crate) const AT_EACH_PLACE: bool = true;
pub(crate) const WRITTEN: &[&str] = &["MaybeUnspelled", "ConditionCompare", "NumberAsText", "ItemOf", "SetState", "SetParameter", "UnsetCustomerList", "SetReceives", "SetActionProp", "SetProp", "SetField", "SetReturns", "SetResource", "SetAnswer", "SetSent", "SetCalled", "SetExpect", "PlainGiven", "PlainListIndex", "PlainMapKey", "PlainLabel", "PlainRole", "PlainContent", "PlainOperand", "PlainRefused", "PlainForList", "NoneNever", "NegativeType", "BranchesOneType", "TemplateShowsWhole", "ListOneType", "ListOneTypeHint", "AttributeNamesValue", "MismatchAtDeclaration", "ListFieldSpelled", "ListFieldUnspelled", "NoFields", "NotIndexable", "CompareNever", "CompareTypes", "CompareNamesMember", "OrderTypes", "NumberAsLength", "TextPlus", "ArithmeticTypes", "CasesOneType", "FirstNotList", "FillReceives", "FillLeading", "ContentLook", "AnswerType", "ExpectStateNoField", "ExpectStateNotIndexable"];

pub const TYPE_MISMATCH: Kind = Kind {
    id: "type.mismatch",
    unit: Unit::Place,
    rule: "Every value has one type, and stands only where that type is taken: a `T` where a `T` is wanted; where an `option<T>` is wanted, write `some(…)` or `none`. Numbers, text, booleans, enum values, shapes and actions never stand for one another, and nothing turns one into another on its own: an element's content is a `string`, and a number shows in a template, `` `${count}` ``.",
    fix: "Write a value of the type this place takes: a number shown as text goes in a template, `` `${count}` ``.",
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
  state count = 3
  view
    column
      text count
      button press=close
        text \"Close\"
"), "count", 1, Stage::Checking),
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
  state count = 3
  view
    column
      text `${count}`
      button press=close
        text \"Close\"
"),
};
