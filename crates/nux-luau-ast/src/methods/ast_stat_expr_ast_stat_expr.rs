use crate::records::ast_expr::AstExpr;
use crate::records::ast_stat_expr::AstStatExpr;

impl AstStatExpr {
    pub fn new(expr: *mut AstExpr) -> Self {
        Self { expr }
    }
}

#[allow(non_snake_case)]
pub fn ast_stat_expr_ast_stat_expr(expr: *mut AstExpr) -> AstStatExpr {
    AstStatExpr::new(expr)
}
