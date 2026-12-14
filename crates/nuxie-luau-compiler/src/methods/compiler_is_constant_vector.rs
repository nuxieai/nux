use crate::enums::type_constant_folding::Type;
use crate::records::compiler::Compiler;
use crate::records::constant::Constant;
use nuxie_luau_ast::records::ast_expr::AstExpr;

impl Compiler {
    pub fn is_constant_vector(&mut self, node: *mut AstExpr) -> bool {
        if let Some(cv) = self.constants.find(&node) {
            return cv.r#type == Type::Type_Vectorf || cv.r#type == Type::Type_Vectord;
        }
        false
    }
}
