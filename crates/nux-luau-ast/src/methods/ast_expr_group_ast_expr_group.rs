use crate::arena::ExprId;
use crate::records::ast_expr_group::AstExprGroup;

impl AstExprGroup {
    pub const fn new(expr: ExprId) -> Self {
        Self { expr }
    }
}

#[allow(non_snake_case)]
pub const fn ast_expr_group_ast_expr_group(expr: ExprId) -> AstExprGroup {
    AstExprGroup::new(expr)
}
