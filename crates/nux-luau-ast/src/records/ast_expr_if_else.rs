use crate::arena::ExprId;

#[derive(Debug, Clone, Copy)]
pub struct AstExprIfElse {
    pub condition: ExprId,
    pub has_then: bool,
    pub true_expr: ExprId,
    pub has_else: bool,
    pub false_expr: ExprId,
}
