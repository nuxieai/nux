use crate::functions::is_constant_false::is_constant_false;
use crate::records::compiler::Compiler;
use nux_luau_ast::arena::ExprId;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn is_constant_false(&self, node: ExprId) -> bool {
        is_constant_false(&self.constants, node)
    }
}
