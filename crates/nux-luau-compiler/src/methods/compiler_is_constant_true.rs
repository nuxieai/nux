use crate::functions::is_constant_true::is_constant_true;
use crate::records::compiler::Compiler;
use nux_luau_ast::arena::ExprId;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn is_constant_true(&self, node: ExprId) -> bool {
        is_constant_true(&self.constants, node)
    }
}
