use crate::arena::{AstSlice, ExprId};

#[derive(Debug, Clone, Copy)]
#[allow(non_camel_case_types)]
pub struct AstStatReturn {
    pub list: AstSlice<ExprId>,
}
