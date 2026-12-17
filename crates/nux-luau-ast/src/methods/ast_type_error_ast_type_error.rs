use crate::arena::{AstSlice, TypeId};
use crate::records::ast_type_error::AstTypeError;

impl AstTypeError {
    pub fn new(types: AstSlice<TypeId>, is_missing: bool, message_index: u32) -> Self {
        Self {
            types,
            is_missing,
            message_index,
        }
    }
}

#[export_name = "luaur_ast_type_error_ast_type_error"]
pub extern "C" fn ast_type_error_ast_type_error(
    types: AstSlice<TypeId>,
    is_missing: bool,
    message_index: u32,
) -> AstTypeError {
    AstTypeError::new(types, is_missing, message_index)
}
