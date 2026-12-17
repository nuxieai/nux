use crate::arena::{AstSlice, ExprId, LocalId};
use crate::records::ast_stat_local::AstStatLocal;
use crate::records::location::Location;

impl AstStatLocal {
    #[allow(clippy::too_many_arguments)]
    pub const fn new(
        vars: AstSlice<LocalId>,
        values: AstSlice<ExprId>,
        equals_sign_location: Option<Location>,
        is_const: bool,
        is_exported: bool,
        keyword_location: Option<Location>,
    ) -> Self {
        Self {
            vars,
            values,
            is_const,
            is_exported,
            keyword_location,
            equals_sign_location,
        }
    }
}

#[allow(non_snake_case)]
#[allow(clippy::too_many_arguments)]
pub const fn ast_stat_local_ast_stat_local(
    vars: AstSlice<LocalId>,
    values: AstSlice<ExprId>,
    equals_sign_location: Option<Location>,
    is_const: bool,
    is_exported: bool,
    keyword_location: Option<Location>,
) -> AstStatLocal {
    AstStatLocal::new(
        vars,
        values,
        equals_sign_location,
        is_const,
        is_exported,
        keyword_location,
    )
}
