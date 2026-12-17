use crate::records::ast_expr::AstExpr;
use crate::records::ast_type_typeof::AstTypeTypeof;

impl AstTypeTypeof {
    pub fn new(expr: *mut AstExpr) -> Self {
        Self { expr }
    }
}

#[allow(non_snake_case)]
pub fn ast_type_typeof_ast_type_typeof(expr: *mut AstExpr) -> AstTypeTypeof {
    AstTypeTypeof::new(expr)
}
