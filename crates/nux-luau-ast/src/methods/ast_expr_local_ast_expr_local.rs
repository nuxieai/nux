use crate::arena::LocalId;
use crate::records::ast_expr_local::AstExprLocal;

impl AstExprLocal {
    pub const fn new(local: LocalId, upvalue: bool) -> Self {
        Self { local, upvalue }
    }
}

#[allow(non_snake_case)]
pub const fn ast_expr_local_ast_expr_local(local: LocalId, upvalue: bool) -> AstExprLocal {
    AstExprLocal::new(local, upvalue)
}
