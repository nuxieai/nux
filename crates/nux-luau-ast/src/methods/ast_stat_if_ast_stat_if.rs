use crate::arena::{BlockId, StatId};
use crate::records::ast_expr::AstExpr;
use crate::records::ast_stat_if::AstStatIf;
use crate::records::location::Location;

impl AstStatIf {
    pub fn new(
        condition: *mut AstExpr,
        thenbody: BlockId,
        elsebody: StatId,
        then_location: Option<Location>,
        else_location: Option<Location>,
    ) -> Self {
        Self {
            condition,
            thenbody,
            elsebody,
            then_location,
            else_location,
        }
    }
}

#[allow(non_snake_case)]
pub fn ast_stat_if_ast_stat_if(
    condition: *mut AstExpr,
    thenbody: BlockId,
    elsebody: StatId,
    then_location: Option<Location>,
    else_location: Option<Location>,
) -> AstStatIf {
    AstStatIf::new(condition, thenbody, elsebody, then_location, else_location)
}
