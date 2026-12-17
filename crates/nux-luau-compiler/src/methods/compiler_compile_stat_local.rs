use crate::records::compile_error::CompileError;
use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_node::AstNode;
use nux_luau_ast::records::ast_stat_local::AstStatLocal;
use nux_luau_bytecode::methods::bytecode_builder_get_string_hash::bytecode_builder_get_string_hash_bytes;
use nux_luau_common::enums::luau_opcode::LuauOpcode;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_stat_local(
        &mut self,
        stat: *mut AstStatLocal,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        unsafe {
            if self.options.optimization_level >= 1
                && self.options.debug_level <= 1
                && self.are_locals_redundant(stat)
            {
                return Ok(());
            }

            let stat_ref = &*stat;
            let stat_vars = self.arena.locals(stat_ref.vars);

            if self.options.optimization_level >= 1
                && stat_vars.len() == 1
                && stat_ref.values.size == 1
            {
                let value = *stat_ref.values.data;
                let re = self.get_expr_local(value);

                if !re.is_null() {
                    if let Some(&local) = stat_vars.first() {
                        let lv_written = self.variables.find(&local).is_some_and(|lv| lv.written);
                        let rv_local = (*re).local;
                        let rv_written =
                            self.variables.find(&rv_local).is_some_and(|rv| rv.written);
                        let reg = self.get_expr_local_reg(value);
                        let lv_exported = self
                            .arena
                            .local(local)
                            .is_some_and(|local| local.is_exported);
                        let rv_exported = self
                            .arena
                            .local(rv_local)
                            .is_some_and(|local| local.is_exported);

                        if reg >= 0 && !lv_written && !rv_written && !lv_exported && !rv_exported {
                            let allocpc = self.bytecode.get_debug_pc();
                            self.push_local(local, reg as u8, allocpc)?;
                            return Ok(());
                        }
                    }
                }
            }

            let vars = self.alloc_reg(stat as *mut AstNode, stat_vars.len() as u32)?;
            let allocpc = self.bytecode.get_debug_pc();

            self.compile_expr_list_temp(&stat_ref.values, vars, stat_vars.len() as u8, true)?;

            for (i, &local) in stat_vars.iter().enumerate() {
                let local_variable = self.variables.find(&local).copied().unwrap_or_default();
                let local_info = self.arena.local(local);

                if nux_luau_common::FFlag::LuauExportValueSyntax.get()
                    && local_info.is_some_and(|info| info.is_exported)
                    && (!nux_luau_common::FFlag::LuauOptimizeExportTable.get()
                        || !local_variable.constant
                        || self.exports.exported_table_cid == -1)
                {
                    if let Some(info) = local_info {
                        self.ensure_export_table(stat as *mut AstNode)?;

                        let bytes = self.names.as_bytes(info.name);
                        let cid = self.bytecode.add_constant_string_bytes(bytes);
                        let hash = bytecode_builder_get_string_hash_bytes(bytes) as u8;
                        if cid < 0 {
                            return Err(self.abort_compile(
                                info.location,
                                format_args!(
                                    "Exceeded constant limit; simplify the code to compile"
                                ),
                            ));
                        }

                        let table_reg = self.get_export_table_reg(stat as *mut AstNode)?;
                        self.bytecode.emit_abc(
                            LuauOpcode::LOP_SETTABLEKS,
                            vars.wrapping_add(i as u8),
                            table_reg,
                            hash,
                        );
                        self.bytecode.emit_aux(cid as u32);
                    }
                } else {
                    self.push_local(local, vars.wrapping_add(i as u8), allocpc)?;
                }
            }
        }

        Ok(())
    }
}
