use crate::arena::ExprId;
use crate::records::ast_stat_expr::AstStatExpr;

impl AstStatExpr {
    pub const fn new(expr: ExprId) -> Self {
        Self { expr }
    }
}

#[allow(non_snake_case)]
pub const fn ast_stat_expr_ast_stat_expr(expr: ExprId) -> AstStatExpr {
    AstStatExpr::new(expr)
}
