use crate::arena::{AstSlice, BlockId, LocalId};
use crate::records::ast_array::AstArray;
use crate::records::ast_expr::AstExpr;
use crate::records::location::Location;

#[derive(Debug, Clone, Copy)]
pub struct AstStatForIn {
    pub vars: AstSlice<LocalId>,
    pub values: AstArray<*mut AstExpr>,
    pub body: BlockId,
    pub has_in: bool,
    pub in_location: Location,
    pub has_do: bool,
    pub do_location: Location,
}
