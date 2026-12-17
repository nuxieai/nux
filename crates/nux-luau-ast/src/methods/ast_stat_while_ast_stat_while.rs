use crate::arena::{BlockId, ExprId};
use crate::records::ast_stat_while::AstStatWhile;
use crate::records::location::Location;

impl AstStatWhile {
    pub const fn new(
        condition: ExprId,
        body: BlockId,
        has_do: bool,
        do_location: Location,
    ) -> Self {
        Self {
            condition,
            body,
            has_do,
            do_location,
        }
    }
}

#[allow(non_snake_case)]
pub const fn ast_stat_while_ast_stat_while(
    condition: ExprId,
    body: BlockId,
    has_do: bool,
    do_location: Location,
) -> AstStatWhile {
    AstStatWhile::new(condition, body, has_do, do_location)
}
