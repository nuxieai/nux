use crate::arena::BlockId;
use crate::records::ast_expr::AstExpr;

#[derive(Debug, Clone, Copy)]
pub struct AstStatRepeat {
    pub condition: *mut AstExpr,
    pub body: BlockId,
    #[allow(non_snake_case)]
    pub DEPRECATED_hasUntil: bool,
}
