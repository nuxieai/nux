use crate::arena::{BlockId, ExprId, LocalId};
use crate::records::location::Location;

#[derive(Debug, Clone, Copy)]
pub struct AstStatFor {
    pub var: LocalId,
    pub from: ExprId,
    pub to: ExprId,
    pub step: ExprId,
    pub body: BlockId,
    pub has_do: bool,
    pub do_location: Location,
}
