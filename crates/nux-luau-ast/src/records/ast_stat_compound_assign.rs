use crate::records::ast_expr::AstExpr;
use crate::records::ast_expr_binary::AstExprBinary_Op;

#[derive(Debug, Clone, Copy)]
pub struct AstStatCompoundAssign {
    pub op: AstExprBinary_Op,
    pub var: *mut AstExpr,
    pub value: *mut AstExpr,
}
