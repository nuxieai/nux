use crate::records::ast_type_singleton_bool::AstTypeSingletonBool;

impl AstTypeSingletonBool {
    pub fn new(value: bool) -> Self {
        Self { value }
    }
}

#[allow(non_snake_case)]
pub fn ast_type_singleton_bool_ast_type_singleton_bool(value: bool) -> AstTypeSingletonBool {
    AstTypeSingletonBool::new(value)
}
