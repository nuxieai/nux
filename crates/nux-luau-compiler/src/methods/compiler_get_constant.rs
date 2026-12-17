use crate::records::compiler::Compiler;
use crate::records::constant::Constant;
use nux_luau_ast::arena::ExprId;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn get_constant(&self, node: ExprId) -> Constant {
        if let Some(cv) = self.constants.find(&node) {
            *cv
        } else {
            Constant::default()
        }
    }
}
