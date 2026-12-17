use crate::arena::{BlockId, ExprId, StatId};
use crate::records::location::Location;

#[derive(Debug, Clone, Copy)]
pub struct AstStatIf {
    pub condition: ExprId,
    pub thenbody: BlockId,
    pub elsebody: StatId,
    pub then_location: Option<Location>,
    pub else_location: Option<Location>,
}
