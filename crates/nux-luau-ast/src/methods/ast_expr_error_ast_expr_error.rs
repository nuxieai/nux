use crate::arena::{AstSlice, ExprId};
use crate::records::ast_expr_error::AstExprError;

impl AstExprError {
    pub const fn new(expressions: AstSlice<ExprId>, message_index: u32) -> Self {
        Self {
            expressions,
            message_index,
        }
    }
}

#[allow(non_snake_case)]
pub const fn ast_expr_error_ast_expr_error(
    expressions: AstSlice<ExprId>,
    message_index: u32,
) -> AstExprError {
    AstExprError::new(expressions, message_index)
}
