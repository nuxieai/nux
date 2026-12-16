use crate::records::compiler::Compiler;
use crate::records::visitor::Visitor;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn visitor_visitor(&self) -> Visitor<'_, 'a, 'enc> {
        Visitor {
            self_: self,
            conflict: [0; 4],
            assigned: [0; 4],
        }
    }
}
