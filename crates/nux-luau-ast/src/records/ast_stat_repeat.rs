use crate::arena::{BlockId, ExprId};

#[derive(Debug, Clone, Copy)]
pub struct AstStatRepeat {
    pub condition: ExprId,
    pub body: BlockId,
    #[allow(non_snake_case)]
    pub DEPRECATED_hasUntil: bool,
}
