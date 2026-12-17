use crate::arena::{AstSlice, TypeId};

#[derive(Debug, Clone, Copy)]
pub struct AstTypeUnion {
    pub types: AstSlice<TypeId>,
}
