use crate::arena::{AstSlice, ExprId};

#[derive(Debug, Clone, Copy)]
pub struct AstExprError {
    pub expressions: AstSlice<ExprId>,
    pub message_index: u32,
}
