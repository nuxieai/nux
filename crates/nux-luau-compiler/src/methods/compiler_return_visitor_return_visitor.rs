use crate::records::compiler::Compiler;
use crate::records::return_visitor::ReturnVisitor;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn return_visitor_return_visitor(&mut self) -> ReturnVisitor<'_, 'a, 'enc> {
        ReturnVisitor {
            self_: self,
            returns_one: true,
        }
    }
}
