use crate::records::compiler::Compiler;
use crate::records::variable::Variable;
use nux_luau_ast::records::ast_stat_local::AstStatLocal;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn are_locals_redundant(&self, stat_ref: &AstStatLocal) -> bool {
        let stat_vars = self.arena.locals(stat_ref.vars);

        // Extra expressions may have side effects
        if stat_ref.values.len() > stat_vars.len() {
            return false;
        }

        for &local_id in stat_vars {
            let Some(local) = self.arena.local(local_id) else {
                return false;
            };

            let Some(v): Option<&Variable> = self.variables.find(&local_id) else {
                return false;
            };

            if !v.constant {
                return false;
            }

            if nux_luau_common::FFlag::LuauExportValueSyntax.get()
                && local.is_exported
                && (!nux_luau_common::FFlag::LuauOptimizeExportTable.get()
                    || self.exports.exported_table_cid == -1)
            {
                // exported locals must be written to the export table
                return false;
            }
        }

        true
    }
}
