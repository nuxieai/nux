use crate::arena::{AstSlice, ExprId};

#[derive(Debug, Clone, Copy)]
#[allow(non_camel_case_types)]
pub struct AstExprTable {
    pub items: AstSlice<Item>,
}

#[derive(Debug, Clone, Copy)]
pub struct Item {
    pub kind: ItemKind,
    pub key: ExprId,
    pub value: ExprId,
}

#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ItemKind {
    List = 0,
    Record = 1,
    General = 2,
}

pub mod Item_ {
    pub use super::ItemKind as Kind;
}
