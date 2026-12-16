use crate::records::ast_stat_continue::AstStatContinue;
use crate::records::ast_visitor::AstVisitor;
use crate::visit::AstVisitable;

impl AstVisitable for AstStatContinue {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        visitor.visit_stat_continue(self as *const Self as *mut core::ffi::c_void);
    }
}
