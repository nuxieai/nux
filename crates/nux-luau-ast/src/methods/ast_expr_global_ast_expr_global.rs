use crate::records::ast_expr_global::AstExprGlobal;
use crate::records::ast_name::AstName;

impl AstExprGlobal {
    pub const fn new(name: AstName) -> Self {
        Self { name }
    }
}

#[allow(non_snake_case)]
pub const fn ast_expr_global_ast_expr_global(name: AstName) -> AstExprGlobal {
    AstExprGlobal::new(name)
}
