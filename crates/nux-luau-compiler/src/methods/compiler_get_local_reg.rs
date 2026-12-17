use crate::records::compiler::Compiler;
use nux_luau_ast::arena::LocalId;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn get_local_reg(&self, local: LocalId) -> i32 {
        match self.locals.find(&local) {
            Some(l) if l.allocated => i32::from(l.reg),
            _ => -1,
        }
    }
}
