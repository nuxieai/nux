use crate::arena::ExprId;
use crate::records::ast_expr_binary::{AstExprBinary, AstExprBinary_Op};

impl AstExprBinary {
    pub const fn new(op: AstExprBinary_Op, left: ExprId, right: ExprId) -> Self {
        Self { op, left, right }
    }
}

#[allow(non_snake_case)]
pub const fn ast_expr_binary_ast_expr_binary(
    op: AstExprBinary_Op,
    left: ExprId,
    right: ExprId,
) -> AstExprBinary {
    AstExprBinary::new(op, left, right)
}
