use crate::records::ast_array::AstArray;
use crate::records::ast_expr::AstExpr;

#[derive(Debug, Clone, Copy)]
pub struct AstStatAssign {
    pub vars: AstArray<*mut AstExpr>,
    pub values: AstArray<*mut AstExpr>,
}
