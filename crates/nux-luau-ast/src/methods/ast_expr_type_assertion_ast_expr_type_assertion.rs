use crate::arena::{ExprId, TypeId};
use crate::records::ast_expr_type_assertion::AstExprTypeAssertion;

impl AstExprTypeAssertion {
    pub const fn new(expr: ExprId, annotation: TypeId) -> Self {
        Self { expr, annotation }
    }
}

#[allow(non_snake_case)]
pub const fn ast_expr_type_assertion_ast_expr_type_assertion(
    expr: ExprId,
    annotation: TypeId,
) -> AstExprTypeAssertion {
    AstExprTypeAssertion::new(expr, annotation)
}
