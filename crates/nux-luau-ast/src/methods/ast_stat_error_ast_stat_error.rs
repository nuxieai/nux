use crate::arena::{AstSlice, StatId};
use crate::records::ast_array::AstArray;
use crate::records::ast_expr::AstExpr;
use crate::records::ast_stat_error::AstStatError;

impl AstStatError {
    pub fn new(
        expressions: AstArray<*mut AstExpr>,
        statements: AstSlice<StatId>,
        message_index: u32,
    ) -> Self {
        Self {
            expressions,
            statements,
            message_index,
        }
    }
}

#[allow(non_snake_case)]
pub fn ast_stat_error_ast_stat_error(
    expressions: AstArray<*mut AstExpr>,
    statements: AstSlice<StatId>,
    message_index: u32,
) -> AstStatError {
    AstStatError::new(expressions, statements, message_index)
}
