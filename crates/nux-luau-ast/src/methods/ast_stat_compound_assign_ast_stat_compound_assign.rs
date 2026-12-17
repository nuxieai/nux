use crate::records::ast_expr::AstExpr;
use crate::records::ast_expr_binary::AstExprBinary_Op;
use crate::records::ast_stat_compound_assign::AstStatCompoundAssign;

impl AstStatCompoundAssign {
    pub fn new(op: AstExprBinary_Op, var: *mut AstExpr, value: *mut AstExpr) -> Self {
        Self { op, var, value }
    }
}

#[allow(non_snake_case)]
pub fn ast_stat_compound_assign_ast_stat_compound_assign(
    op: AstExprBinary_Op,
    var: *mut AstExpr,
    value: *mut AstExpr,
) -> AstStatCompoundAssign {
    AstStatCompoundAssign::new(op, var, value)
}
