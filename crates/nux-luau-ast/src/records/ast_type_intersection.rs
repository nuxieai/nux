use crate::arena::{AstSlice, TypeId};

#[derive(Debug, Clone, Copy)]
pub struct AstTypeIntersection {
    pub types: AstSlice<TypeId>,
}
