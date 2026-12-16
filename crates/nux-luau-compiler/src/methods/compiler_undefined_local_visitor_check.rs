use crate::records::undefined_local_visitor::UndefinedLocalVisitor;
use nux_luau_ast::records::ast_local::AstLocal;

impl UndefinedLocalVisitor<'_, '_, '_> {
    pub fn check(&mut self, local: *mut AstLocal) {
        if self.undef.is_null() && self.locals.contains(&local) {
            self.undef = local;
        }
    }
}
