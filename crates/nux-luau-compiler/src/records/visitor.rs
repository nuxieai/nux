#[derive(Debug, Clone)]
pub struct Visitor<'b, 'a, 'enc> {
    pub(crate) self_: &'b crate::records::compiler::Compiler<'a, 'enc>,
    pub(crate) conflict: [u64; 4],
    pub(crate) assigned: [u64; 4],
}

impl nux_luau_ast::records::ast_visitor::AstVisitor for Visitor<'_, '_, '_> {
    fn visit_expr_local(&mut self, node: *mut core::ffi::c_void) -> bool {
        self.visit_ast_expr_local(node.cast())
    }
}
