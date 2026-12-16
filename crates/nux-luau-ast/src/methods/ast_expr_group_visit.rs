use crate::records::ast_expr_group::AstExprGroup;
use crate::records::ast_visitor::AstVisitor;
use crate::visit::AstVisitable;

impl AstVisitable for AstExprGroup {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_expr_group(self as *const Self as *mut core::ffi::c_void) {
            unsafe {
                crate::visit::ast_expr_visit(self.expr, visitor);
            }
        }
    }
}
