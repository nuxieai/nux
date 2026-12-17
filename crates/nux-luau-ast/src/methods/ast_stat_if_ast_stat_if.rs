use crate::arena::{BlockId, ExprId, StatId};
use crate::records::ast_stat_if::AstStatIf;
use crate::records::location::Location;

impl AstStatIf {
    pub const fn new(
        condition: ExprId,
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
pub const fn ast_stat_if_ast_stat_if(
    condition: ExprId,
    thenbody: BlockId,
    elsebody: StatId,
    then_location: Option<Location>,
    else_location: Option<Location>,
) -> AstStatIf {
    AstStatIf::new(condition, thenbody, elsebody, then_location, else_location)
}
