use crate::records::ast_expr::AstExpr;

#[derive(Debug, Clone, Copy)]
pub struct AstStatExpr {
    pub expr: *mut AstExpr,
}
