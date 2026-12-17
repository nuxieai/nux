use crate::arena::{AstSlice, ExprId};
use crate::records::ast_stat_assign::AstStatAssign;

impl AstStatAssign {
    pub const fn new(vars: AstSlice<ExprId>, values: AstSlice<ExprId>) -> Self {
        Self { vars, values }
    }
}

#[allow(non_snake_case)]
pub const fn ast_stat_assign_ast_stat_assign(
    vars: AstSlice<ExprId>,
    values: AstSlice<ExprId>,
) -> AstStatAssign {
    AstStatAssign::new(vars, values)
}
