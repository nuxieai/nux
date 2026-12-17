use crate::arena::{ExprId, FuncId};

#[derive(Debug, Clone, Copy)]
pub struct AstStatFunction {
    pub name: ExprId,
    pub func: FuncId,
}
