use crate::arena::AstSlice;
use crate::records::ast_type_singleton_string::AstTypeSingletonString;

impl AstTypeSingletonString {
    pub fn new(value: AstSlice<u8>) -> Self {
        Self { value }
    }
}

#[allow(non_snake_case)]
pub fn ast_type_singleton_string_ast_type_singleton_string(
    value: AstSlice<u8>,
) -> AstTypeSingletonString {
    AstTypeSingletonString::new(value)
}
