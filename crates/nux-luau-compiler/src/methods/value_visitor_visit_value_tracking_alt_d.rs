use crate::records::value_visitor::ValueVisitor;
use nux_luau_ast::records::ast_stat_local_function::AstStatLocalFunction;

impl ValueVisitor {
    pub fn visit_ast_stat_local_function(&mut self, node: *mut AstStatLocalFunction) -> bool {
        unsafe {
            let node_ref = &*node;
            if let Some(var) = self.variables.get_or_insert(node_ref.name as *mut _) {
                var.init = node_ref.func as *mut _;
            }

            if nux_luau_common::FFlag::LuauOptimizeExportTable.get()
                && !self.exported_functions.is_null()
                && (*node_ref.name).is_exported
            {
                (*self.exported_functions).insert(node_ref.name);
                (*self.exported_variables).push(node_ref.name);
            }
        }

        true
    }
}
