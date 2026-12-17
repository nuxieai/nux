use crate::arena::ExprId;
use crate::records::ast_expr_unary::{AstExprUnary, AstExprUnaryOp};

impl AstExprUnary {
    pub const fn new(op: AstExprUnaryOp, expr: ExprId) -> Self {
        Self { op, expr }
    }
}

#[allow(non_snake_case)]
pub const fn ast_expr_unary_ast_expr_unary(op: AstExprUnaryOp, expr: ExprId) -> AstExprUnary {
    AstExprUnary::new(op, expr)
}
