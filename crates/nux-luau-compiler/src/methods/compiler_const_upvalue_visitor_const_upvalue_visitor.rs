use crate::records::compiler::Compiler;
use crate::records::const_upvalue_visitor::ConstUpvalueVisitor;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn const_upvalue_visitor_const_upvalue_visitor(&self) -> ConstUpvalueVisitor<'_, 'a, 'enc> {
        ConstUpvalueVisitor {
            self_: self,
            upvals: Vec::new(),
        }
    }
}
