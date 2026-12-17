use crate::arena::{BlockId, LocalId};
use crate::records::ast_expr::AstExpr;
use crate::records::location::Location;

#[derive(Debug, Clone, Copy)]
pub struct AstStatFor {
    pub var: LocalId,
    pub from: *mut AstExpr,
    pub to: *mut AstExpr,
    pub step: *mut AstExpr,
    pub body: BlockId,
    pub has_do: bool,
    pub do_location: Location,
}
