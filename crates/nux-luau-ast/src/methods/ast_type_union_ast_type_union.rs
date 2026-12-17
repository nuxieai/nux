use crate::arena::{AstSlice, TypeId};
use crate::records::ast_type_union::AstTypeUnion;

impl AstTypeUnion {
    pub fn new(types: AstSlice<TypeId>) -> Self {
        Self { types }
    }
}

#[allow(non_snake_case)]
pub fn ast_type_union_ast_type_union(types: AstSlice<TypeId>) -> AstTypeUnion {
    AstTypeUnion::new(types)
}
