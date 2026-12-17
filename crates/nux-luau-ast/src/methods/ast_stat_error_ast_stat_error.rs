use crate::arena::{AstSlice, ExprId, StatId};
use crate::records::ast_stat_error::AstStatError;

impl AstStatError {
    pub const fn new(
        expressions: AstSlice<ExprId>,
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
pub const fn ast_stat_error_ast_stat_error(
    expressions: AstSlice<ExprId>,
    statements: AstSlice<StatId>,
    message_index: u32,
) -> AstStatError {
    AstStatError::new(expressions, statements, message_index)
}
