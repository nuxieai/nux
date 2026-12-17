use crate::arena::BlockId;
use crate::records::ast_expr::AstExpr;
use crate::records::ast_stat_repeat::AstStatRepeat;

impl AstStatRepeat {
    #[allow(non_snake_case)]
    pub fn new(condition: *mut AstExpr, body: BlockId, DEPRECATED_hasUntil: bool) -> Self {
        Self {
            condition,
            body,
            DEPRECATED_hasUntil,
        }
    }
}

#[allow(non_snake_case)]
pub fn ast_stat_repeat_ast_stat_repeat(
    condition: *mut AstExpr,
    body: BlockId,
    DEPRECATED_hasUntil: bool,
) -> AstStatRepeat {
    AstStatRepeat::new(condition, body, DEPRECATED_hasUntil)
}
