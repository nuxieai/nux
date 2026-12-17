use crate::arena::ExprId;

#[derive(Debug, Clone, Copy)]
pub struct AstStatExpr {
    pub expr: ExprId,
}
