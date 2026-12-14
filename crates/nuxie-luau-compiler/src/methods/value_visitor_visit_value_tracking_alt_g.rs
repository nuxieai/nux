use crate::records::value_visitor::ValueVisitor;
use nuxie_luau_ast::records::ast_stat_class::AstStatClass;

impl ValueVisitor {
    pub fn visit_ast_stat_class(&mut self, decl: *mut AstStatClass) -> bool {
        if !nuxie_luau_common::FFlag::DebugLuauUserDefinedClasses.get() {
            return false;
        }

        unsafe {
            let local = (*decl).name;
            *self.class_locals.get_or_insert((*local).name) = local;
            self.variables.get_or_insert(local).written = true;
        }

        true
    }
}
