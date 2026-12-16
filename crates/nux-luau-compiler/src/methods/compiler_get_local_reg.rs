use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_local::AstLocal;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn get_local_reg(&self, local: *mut AstLocal) -> i32 {
        match self.locals.find(&local) {
            Some(l) if l.allocated => i32::from(l.reg),
            _ => -1,
        }
    }
}
