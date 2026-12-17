use crate::enums::type_constant_folding::Type;
use crate::records::compiler::Compiler;
use nux_luau_ast::arena::ExprId;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn is_constant_vector(&self, node: ExprId) -> bool {
        if let Some(cv) = self.constants.find(&node) {
            return cv.r#type == Type::Type_Vectorf || cv.r#type == Type::Type_Vectord;
        }
        false
    }
}
