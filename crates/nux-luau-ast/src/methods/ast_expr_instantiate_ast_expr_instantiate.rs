use crate::arena::{AstSlice, ExprId};
use crate::records::ast_expr_instantiate::AstExprInstantiate;
use crate::records::ast_type_or_pack::AstTypeOrPack;

impl AstExprInstantiate {
    pub const fn new(expr: ExprId, type_arguments: AstSlice<AstTypeOrPack>) -> Self {
        Self {
            expr,
            type_arguments,
        }
    }
}

#[allow(non_snake_case)]
pub const fn ast_expr_instantiate_ast_expr_instantiate(
    expr: ExprId,
    type_arguments: AstSlice<AstTypeOrPack>,
) -> AstExprInstantiate {
    AstExprInstantiate::new(expr, type_arguments)
}
