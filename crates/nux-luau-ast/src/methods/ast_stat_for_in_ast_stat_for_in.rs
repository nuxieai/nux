use crate::arena::{AstSlice, BlockId, LocalId};
use crate::records::ast_array::AstArray;
use crate::records::ast_expr::AstExpr;
use crate::records::ast_stat_for_in::AstStatForIn;
use crate::records::location::Location;

impl AstStatForIn {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        vars: AstSlice<LocalId>,
        values: AstArray<*mut AstExpr>,
        body: BlockId,
        has_in: bool,
        in_location: Location,
        has_do: bool,
        do_location: Location,
    ) -> Self {
        Self {
            vars,
            values,
            body,
            has_in,
            in_location,
            has_do,
            do_location,
        }
    }
}

#[allow(non_snake_case)]
#[allow(clippy::too_many_arguments)]
pub fn ast_stat_for_in_ast_stat_for_in(
    vars: AstSlice<LocalId>,
    values: AstArray<*mut AstExpr>,
    body: BlockId,
    has_in: bool,
    in_location: Location,
    has_do: bool,
    do_location: Location,
) -> AstStatForIn {
    AstStatForIn::new(vars, values, body, has_in, in_location, has_do, do_location)
}
