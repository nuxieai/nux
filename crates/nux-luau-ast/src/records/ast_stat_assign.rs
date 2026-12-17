use crate::arena::{AstSlice, ExprId};

#[derive(Debug, Clone, Copy)]
pub struct AstStatAssign {
    pub vars: AstSlice<ExprId>,
    pub values: AstSlice<ExprId>,
}
