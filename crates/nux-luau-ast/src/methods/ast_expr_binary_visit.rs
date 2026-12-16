use crate::records::ast_expr_binary::AstExprBinary;
use crate::records::ast_visitor::AstVisitor;
use crate::visit::{ast_expr_visit, AstVisitable};

impl AstVisitable for AstExprBinary {
    fn visit(&self, visitor: &mut dyn AstVisitor) {
        if visitor.visit_expr_binary(self as *const Self as *mut core::ffi::c_void) {
            unsafe {
                ast_expr_visit(self.left, visitor);
                ast_expr_visit(self.right, visitor);
            }
        }
    }
}
