use crate::arena::{BlockId, ExprId, LocalId};
use crate::records::ast_stat_for::AstStatFor;
use crate::records::location::Location;

impl AstStatFor {
    #[allow(clippy::too_many_arguments)]
    pub const fn new(
        var: LocalId,
        from: ExprId,
        to: ExprId,
        step: ExprId,
        body: BlockId,
        has_do: bool,
        do_location: Location,
    ) -> Self {
        Self {
            var,
            from,
            to,
            step,
            body,
            has_do,
            do_location,
        }
    }
}

#[allow(non_snake_case)]
#[allow(clippy::too_many_arguments)]
pub const fn ast_stat_for_ast_stat_for(
    var: LocalId,
    from: ExprId,
    to: ExprId,
    step: ExprId,
    body: BlockId,
    has_do: bool,
    do_location: Location,
) -> AstStatFor {
    AstStatFor::new(var, from, to, step, body, has_do, do_location)
}
