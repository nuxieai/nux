use crate::records::ast_array::AstArray;
use crate::records::ast_expr::AstExpr;
use crate::records::ast_stat_assign::AstStatAssign;

impl AstStatAssign {
    pub fn new(vars: AstArray<*mut AstExpr>, values: AstArray<*mut AstExpr>) -> Self {
        Self { vars, values }
    }
}

#[allow(non_snake_case)]
pub fn ast_stat_assign_ast_stat_assign(
    vars: AstArray<*mut AstExpr>,
    values: AstArray<*mut AstExpr>,
) -> AstStatAssign {
    AstStatAssign::new(vars, values)
}
