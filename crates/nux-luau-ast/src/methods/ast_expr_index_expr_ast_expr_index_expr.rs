use crate::arena::ExprId;
use crate::records::ast_expr_index_expr::AstExprIndexExpr;

impl AstExprIndexExpr {
    pub const fn new(expr: ExprId, index: ExprId) -> Self {
        Self { expr, index }
    }
}

#[allow(non_snake_case)]
pub const fn ast_expr_index_expr_ast_expr_index_expr(
    expr: ExprId,
    index: ExprId,
) -> AstExprIndexExpr {
    AstExprIndexExpr::new(expr, index)
}
