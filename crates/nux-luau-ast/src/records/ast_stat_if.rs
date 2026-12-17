use crate::arena::{BlockId, StatId};
use crate::records::ast_expr::AstExpr;
use crate::records::location::Location;

#[derive(Debug, Clone, Copy)]
pub struct AstStatIf {
    pub condition: *mut AstExpr,
    pub thenbody: BlockId,
    pub elsebody: StatId,
    pub then_location: Option<Location>,
    pub else_location: Option<Location>,
}
