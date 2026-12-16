use crate::records::const_upvalue_visitor::ConstUpvalueVisitor;
use nux_luau_ast::records::ast_expr_function::AstExprFunction;

impl ConstUpvalueVisitor<'_, '_, '_> {
    pub fn visit_ast_expr_function(&mut self, _node: *mut AstExprFunction) -> bool {
        false
    }
}
