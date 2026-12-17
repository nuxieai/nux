use crate::arena::ExprId;
use crate::records::ast_type_typeof::AstTypeTypeof;

impl AstTypeTypeof {
    pub const fn new(expr: ExprId) -> Self {
        Self { expr }
    }
}

#[allow(non_snake_case)]
pub const fn ast_type_typeof_ast_type_typeof(expr: ExprId) -> AstTypeTypeof {
    AstTypeTypeof::new(expr)
}
