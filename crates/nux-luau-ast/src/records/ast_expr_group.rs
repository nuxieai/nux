use crate::arena::ExprId;

#[derive(Debug, Clone, Copy)]
pub struct AstExprGroup {
    pub expr: ExprId,
}
