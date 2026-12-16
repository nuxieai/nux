use crate::records::compiler::Compiler;
use crate::records::constant::Constant;
use nux_luau_ast::records::ast_expr::AstExpr;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn get_constant(&mut self, node: *mut AstExpr) -> Constant {
        if let Some(cv) = self.constants.find(&node) {
            *cv
        } else {
            Constant::default()
        }
    }
}
