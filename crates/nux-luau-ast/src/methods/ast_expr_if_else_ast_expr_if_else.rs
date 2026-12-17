use crate::arena::ExprId;
use crate::records::ast_expr_if_else::AstExprIfElse;

impl AstExprIfElse {
    pub const fn new(
        condition: ExprId,
        has_then: bool,
        true_expr: ExprId,
        has_else: bool,
        false_expr: ExprId,
    ) -> Self {
        Self {
            condition,
            has_then,
            true_expr,
            has_else,
            false_expr,
        }
    }
}

#[allow(non_snake_case)]
pub const fn ast_expr_if_else_ast_expr_if_else(
    condition: ExprId,
    has_then: bool,
    true_expr: ExprId,
    has_else: bool,
    false_expr: ExprId,
) -> AstExprIfElse {
    AstExprIfElse::new(condition, has_then, true_expr, has_else, false_expr)
}
