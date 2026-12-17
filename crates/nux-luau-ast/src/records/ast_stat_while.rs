use crate::arena::BlockId;
use crate::records::ast_expr::AstExpr;
use crate::records::location::Location;

#[derive(Debug, Clone, Copy)]
pub struct AstStatWhile {
    pub condition: *mut AstExpr,
    pub body: BlockId,
    pub has_do: bool,
    pub do_location: Location,
}
