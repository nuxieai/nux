use crate::arena::ExprId;
use crate::records::ast_expr_binary::AstExprBinary_Op;
use crate::records::ast_stat_compound_assign::AstStatCompoundAssign;

impl AstStatCompoundAssign {
    pub const fn new(op: AstExprBinary_Op, var: ExprId, value: ExprId) -> Self {
        Self { op, var, value }
    }
}

#[allow(non_snake_case)]
pub const fn ast_stat_compound_assign_ast_stat_compound_assign(
    op: AstExprBinary_Op,
    var: ExprId,
    value: ExprId,
) -> AstStatCompoundAssign {
    AstStatCompoundAssign::new(op, var, value)
}
