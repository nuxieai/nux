use crate::arena::{AstSlice, ExprId};
use crate::records::ast_expr_interp_string::AstExprInterpString;

impl AstExprInterpString {
    pub const fn new(strings: AstSlice<AstSlice<u8>>, expressions: AstSlice<ExprId>) -> Self {
        Self {
            strings,
            expressions,
        }
    }
}

#[allow(non_snake_case)]
pub const fn ast_expr_interp_string_ast_expr_interp_string(
    strings: AstSlice<AstSlice<u8>>,
    expressions: AstSlice<ExprId>,
) -> AstExprInterpString {
    AstExprInterpString::new(strings, expressions)
}
