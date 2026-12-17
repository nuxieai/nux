use crate::arena::{AstSlice, TypeId};
use crate::records::ast_type_intersection::AstTypeIntersection;

impl AstTypeIntersection {
    pub fn new(types: AstSlice<TypeId>) -> Self {
        Self { types }
    }
}

#[allow(non_snake_case)]
pub fn ast_type_intersection_ast_type_intersection(types: AstSlice<TypeId>) -> AstTypeIntersection {
    AstTypeIntersection::new(types)
}
