use crate::arena::{BlockId, ExprId};
use crate::records::location::Location;

#[derive(Debug, Clone, Copy)]
pub struct AstStatWhile {
    pub condition: ExprId,
    pub body: BlockId,
    pub has_do: bool,
    pub do_location: Location,
}
