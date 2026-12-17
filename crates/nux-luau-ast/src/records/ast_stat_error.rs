use crate::arena::{AstSlice, StatId};
use crate::records::ast_array::AstArray;
use crate::records::ast_expr::AstExpr;

#[derive(Debug, Clone, Copy)]
pub struct AstStatError {
    pub expressions: AstArray<*mut AstExpr>,
    pub statements: AstSlice<StatId>,
    pub message_index: u32,
}
