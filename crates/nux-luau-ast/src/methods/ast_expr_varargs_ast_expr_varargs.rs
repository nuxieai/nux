use crate::records::ast_expr_varargs::AstExprVarargs;

impl AstExprVarargs {
    pub const fn new() -> Self {
        Self
    }
}

impl Default for AstExprVarargs {
    fn default() -> Self {
        Self::new()
    }
}

#[allow(non_snake_case)]
pub const fn ast_expr_varargs_ast_expr_varargs() -> AstExprVarargs {
    AstExprVarargs::new()
}
