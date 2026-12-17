use crate::records::ast_expr_constant_nil::AstExprConstantNil;

impl AstExprConstantNil {
    pub const fn new() -> Self {
        Self
    }
}

impl Default for AstExprConstantNil {
    fn default() -> Self {
        Self::new()
    }
}

#[allow(non_snake_case)]
pub const fn ast_expr_constant_nil_ast_expr_constant_nil() -> AstExprConstantNil {
    AstExprConstantNil::new()
}
