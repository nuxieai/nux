use crate::records::ast_expr_constant_bool::AstExprConstantBool;

impl AstExprConstantBool {
    pub const fn new(value: bool) -> Self {
        Self { value }
    }
}

#[allow(non_snake_case)]
pub const fn ast_expr_constant_bool_ast_expr_constant_bool(value: bool) -> AstExprConstantBool {
    AstExprConstantBool::new(value)
}
