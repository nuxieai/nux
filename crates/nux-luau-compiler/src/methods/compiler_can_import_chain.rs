use crate::enums::global::Global;
use crate::functions::get_global_state::get_global_state;
use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_expr_global::AstExprGlobal;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn can_import_chain(&self, expr: &AstExprGlobal) -> bool {
        if self.options.optimization_level < 1 {
            return false;
        }

        get_global_state(&self.globals, expr.name) == Global::Default
    }
}
