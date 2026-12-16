use crate::records::compiler::Compiler;
use crate::records::reg_scope::RegScope;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn reg_scope_compiler(&mut self) -> RegScope<'a, 'enc> {
        RegScope {
            self_: self as *mut Compiler<'a, 'enc>,
            old_top: self.reg_top,
        }
    }
}
