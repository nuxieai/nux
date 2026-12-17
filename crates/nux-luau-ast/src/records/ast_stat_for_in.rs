use crate::arena::{AstSlice, BlockId, ExprId, LocalId};
use crate::records::location::Location;

#[derive(Debug, Clone, Copy)]
pub struct AstStatForIn {
    pub vars: AstSlice<LocalId>,
    pub values: AstSlice<ExprId>,
    pub body: BlockId,
    pub has_in: bool,
    pub in_location: Location,
    pub has_do: bool,
    pub do_location: Location,
}
