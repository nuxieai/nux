use crate::arena::{AstSlice, TypeId};

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct AstTypeError {
    pub types: AstSlice<TypeId>,
    pub is_missing: bool,
    pub message_index: u32,
}
