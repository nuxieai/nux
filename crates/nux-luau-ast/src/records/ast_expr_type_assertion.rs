use crate::arena::{ExprId, TypeId};

#[derive(Debug, Clone, Copy)]
pub struct AstExprTypeAssertion {
    pub expr: ExprId,
    pub annotation: TypeId,
}
