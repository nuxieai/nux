use crate::arena::ExprId;

#[derive(Debug, Clone, Copy)]
pub struct AstTypeTypeof {
    pub expr: ExprId,
}
