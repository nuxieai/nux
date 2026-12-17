use crate::arena::TypeId;
use crate::records::ast_type_group::AstTypeGroup;

impl AstTypeGroup {
    pub fn new(type_: TypeId) -> Self {
        Self { type_ }
    }
}

#[allow(non_snake_case)]
pub fn ast_type_group_ast_type_group(type_: TypeId) -> AstTypeGroup {
    AstTypeGroup::new(type_)
}
