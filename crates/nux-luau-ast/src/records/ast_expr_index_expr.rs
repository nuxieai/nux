use crate::arena::ExprId;

#[derive(Debug, Clone, Copy)]
pub struct AstExprIndexExpr {
    pub expr: ExprId,
    pub index: ExprId,
}
