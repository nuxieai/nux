use crate::records::value_visitor::ValueVisitor;
use nux_luau_ast::records::ast_stat_class::AstStatClass;

impl ValueVisitor {
    pub fn visit_ast_stat_class(&mut self, decl: *mut AstStatClass) -> bool {
        if !nux_luau_common::FFlag::DebugLuauUserDefinedClasses.get() {
            return false;
        }

        unsafe {
            let local = (*decl).name;
            self.class_locals.set((*local).name, local);
            if let Some(var) = self.variables.get_or_insert(local) {
                var.written = true;
            }
        }

        true
    }
}
