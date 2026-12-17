use crate::arena::BlockId;
use crate::records::ast_expr::AstExpr;
use crate::records::ast_stat_while::AstStatWhile;
use crate::records::location::Location;

impl AstStatWhile {
    pub fn new(
        condition: *mut AstExpr,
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
pub fn ast_stat_while_ast_stat_while(
    condition: *mut AstExpr,
    body: BlockId,
    has_do: bool,
    do_location: Location,
) -> AstStatWhile {
    AstStatWhile::new(condition, body, has_do, do_location)
}
