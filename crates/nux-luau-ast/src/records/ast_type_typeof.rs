use crate::records::ast_expr::AstExpr;

#[derive(Debug, Clone, Copy)]
pub struct AstTypeTypeof {
    pub expr: *mut AstExpr,
}
