use crate::arena::{AstSlice, ExprId, StatId};

#[derive(Debug, Clone, Copy)]
pub struct AstStatError {
    pub expressions: AstSlice<ExprId>,
    pub statements: AstSlice<StatId>,
    pub message_index: u32,
}
