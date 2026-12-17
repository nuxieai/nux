use crate::arena::{BlockId, ExprId};
use crate::records::ast_stat_repeat::AstStatRepeat;

impl AstStatRepeat {
    #[allow(non_snake_case)]
    pub const fn new(condition: ExprId, body: BlockId, DEPRECATED_hasUntil: bool) -> Self {
        Self {
            condition,
            body,
            DEPRECATED_hasUntil,
        }
    }
}

#[allow(non_snake_case)]
pub const fn ast_stat_repeat_ast_stat_repeat(
    condition: ExprId,
    body: BlockId,
    DEPRECATED_hasUntil: bool,
) -> AstStatRepeat {
    AstStatRepeat::new(condition, body, DEPRECATED_hasUntil)
}
