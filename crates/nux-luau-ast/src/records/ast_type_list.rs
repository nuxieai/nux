use crate::arena::{AstSlice, TypeId, TypePackId};

#[allow(non_camel_case_types)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AstTypeList {
    pub types: AstSlice<TypeId>,
    pub tail_type: TypePackId,
}
