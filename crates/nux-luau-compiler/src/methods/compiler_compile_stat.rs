use crate::records::compiler::Compiler;
use nux_luau_ast::arena::{BlockId, StatId};
use nux_luau_ast::records::ast_expr::AstExprKind;
use nux_luau_ast::records::ast_stat::{AstStatKind, AstStatNode};
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a, 'enc> Compiler<'a, 'enc> {
    #[inline(never)]
    pub(crate) fn compile_stat_block(
        &mut self,
        block_id: BlockId,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        let Some(block) = self.arena.block(block_id) else {
            return Ok(());
        };
        self.set_debug_line_location(&block.location);
        let saved_reg_top = self.reg_top;
        let old_locals = self.local_stack.len();
        if nux_luau_common::FFlag::LuauExportValueSyntax.get() {
            self.block_depth = self.block_depth.saturating_add(1);
        }
        for &body_stat in self.arena.stats(block.body) {
            self.compile_stat(body_stat)?;
            if self.always_terminates(body_stat) {
                break;
            }
        }
        if nux_luau_common::FFlag::LuauExportValueSyntax.get() {
            self.block_depth = self.block_depth.saturating_sub(1);
        }
        self.close_locals(old_locals);
        self.pop_locals(old_locals);
        self.reg_top = saved_reg_top;
        Ok(())
    }

    #[inline(never)]
    fn compile_stat_other(
        &mut self,
        stat_id: StatId,
        node: &AstStatNode,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        match node.kind {
            AstStatKind::Break(_) => {
                LUAU_ASSERT!(!self.loops.is_empty());
                if let Some(l) = self.loops.last() {
                    let off = l.local_offset;
                    self.close_locals(off);
                }
                let label = self.bytecode.emit_label();
                self.bytecode.emit_ad(LuauOpcode::LOP_JUMP, 0, 0);
                self.loop_jumps.push(crate::records::loop_jump::LoopJump {
                    r#type: crate::enums::type_compiler::Type::Break,
                    label,
                });
            }

            AstStatKind::Continue(_) => {
                LUAU_ASSERT!(!self.loops.is_empty());
                if let Some(l) = self.loops.last_mut() {
                    if l.continue_used.is_none() {
                        l.continue_used = stat_id;
                    }
                    let off = l.local_offset_continue;
                    self.close_locals(off);
                }
                let label = self.bytecode.emit_label();
                self.bytecode.emit_ad(LuauOpcode::LOP_JUMP, 0, 0);
                self.loop_jumps.push(crate::records::loop_jump::LoopJump {
                    r#type: crate::enums::type_compiler::Type::Continue,
                    label,
                });
            }

            AstStatKind::Return(stat) => {
                if self.options.optimization_level >= 2 && !self.inline_frames.is_empty() {
                    self.compile_inline_return(node.location, &stat, false)?;
                } else {
                    self.compile_stat_return(node.location, &stat)?;
                }
            }

            AstStatKind::Expr(stat) => {
                if let Some(&expr_node) = self.arena.expr(stat.expr) {
                    if let AstExprKind::Call(call_id) = expr_node.kind {
                        if let Some(&call_ref) = self.arena.expr_call(call_id) {
                            self.compile_expr_call(
                                stat.expr,
                                expr_node.location,
                                &call_ref,
                                self.reg_top as u8,
                                0,
                                false,
                                false,
                            )?;
                        }
                    } else {
                        self.compile_expr_side(stat.expr)?;
                    }
                }
            }

            AstStatKind::Local(local_id) => {
                if let Some(stat) = self.arena.stat_local(local_id) {
                    if nux_luau_common::FFlag::LuauExportValueSyntax.get() {
                        let stat_vars = self.arena.locals(stat.vars);
                        for &var in stat_vars {
                            self.check_exported_local(var, &node.location)?;
                        }
                    }
                    self.compile_stat_local(node.location, stat)?;
                }
            }

            AstStatKind::For(for_id) => {
                if let Some(stat) = self.arena.stat_for(for_id) {
                    self.compile_stat_for(stat_id, node.location, stat)?;
                }
            }

            AstStatKind::ForIn(for_in_id) => {
                if let Some(stat) = self.arena.stat_for_in(for_in_id) {
                    self.compile_stat_for_in(node.location, stat)?;
                }
            }

            AstStatKind::Assign(assign_id) => {
                if let Some(stat) = self.arena.stat_assign(assign_id) {
                    self.compile_stat_assign(node.location, stat)?;
                }
            }

            AstStatKind::CompoundAssign(ca_id) => {
                if let Some(stat) = self.arena.stat_compound_assign(ca_id) {
                    self.compile_stat_compound_assign(node.location, stat)?;
                }
            }

            AstStatKind::Function(stat) => {
                self.compile_stat_function(node.location, &stat)?;
            }

            AstStatKind::LocalFunction(fn_id) => {
                if let Some(stat) = self.arena.stat_local_function(fn_id) {
                    let stat_name = stat.name;
                    let stat_name_local = self.arena.local(stat_name);
                    if nux_luau_common::FFlag::LuauExportValueSyntax.get()
                        && !nux_luau_common::FFlag::LuauOptimizeExportTable.get()
                        && stat_name_local.is_some_and(|local| local.is_exported)
                    {
                        if let Some(local) = stat_name_local {
                            self.check_exported_local(stat_name, &node.location)?;

                            self.ensure_export_table(node.location)?;

                            let saved_reg_top = self.reg_top;
                            let var = self.alloc_reg_loc(node.location, 1)?;
                            self.compile_expr_function(stat.func, var)?;

                            let bytes = self.names.as_bytes(local.name);
                            let cid = self.bytecode.add_constant_string_bytes(bytes);
                            let hash = nux_luau_bytecode::methods::bytecode_builder_get_string_hash::bytecode_builder_get_string_hash_bytes(bytes) as u8;
                            if cid < 0 {
                                return Err(self.abort_compile(
                                    local.location,
                                    format_args!(
                                        "Exceeded constant limit; simplify the code to compile"
                                    ),
                                ));
                            }

                            let table_reg = self.get_export_table_reg(node.location)?;
                            self.bytecode.emit_abc(
                                LuauOpcode::LOP_SETTABLEKS,
                                var,
                                table_reg,
                                hash,
                            );
                            self.bytecode.emit_aux(cid as u32);
                            self.reg_top = saved_reg_top;
                        }
                    } else {
                        // kDefaultAllocPc sentinel (push_local treats !0 as "use debugpc").
                        let var = self.alloc_reg_loc(node.location, 1)?;

                        self.push_local(stat_name, var, !0u32)?;
                        self.compile_expr_function(stat.func, var)?;

                        // We *have* to pushLocal before compiling the function (it may refer
                        // to the local as an upvalue), but that means the local's debugpc is
                        // an instruction before its value is established; fix it up afterwards.
                        let debugpc = self.bytecode.get_debug_pc();
                        if let Some(local) = self.locals.get_or_insert(stat_name) {
                            local.debugpc = debugpc;
                        }
                    }
                }
            }

            AstStatKind::Class(class_id) => {
                if nux_luau_common::FFlag::DebugLuauUserDefinedClasses.get() {
                    if let Some(stat) = self.arena.stat_class(class_id) {
                        self.compile_class_declaration(node.location, stat)?;
                    }
                }
            }

            AstStatKind::Block(_)
            | AstStatKind::If(_)
            | AstStatKind::While(_)
            | AstStatKind::Repeat(_)
            | AstStatKind::TypeAlias(_)
            | AstStatKind::TypeFunction(_)
            | AstStatKind::DeclareGlobal(_)
            | AstStatKind::DeclareFunction(_)
            | AstStatKind::DeclareExternType(_)
            | AstStatKind::Error(_) => {}
        }

        Ok(())
    }

    pub fn compile_stat(
        &mut self,
        stat_id: StatId,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        let Some(&node) = self.arena.stat(stat_id) else {
            return Ok(());
        };
        self.set_debug_line_location(&node.location);
        if self.options.coverage_level >= 1 && self.needs_coverage_stat(&node) {
            self.bytecode.emit_abc(LuauOpcode::LOP_COVERAGE, 0, 0, 0);
        }

        match node.kind {
            AstStatKind::Block(block_id) => self.compile_stat_block(block_id),
            AstStatKind::If(if_id) => {
                if let Some(stat) = self.arena.stat_if(if_id) {
                    self.compile_stat_if(node.location, stat)
                } else {
                    Ok(())
                }
            }
            AstStatKind::While(while_id) => {
                if let Some(stat) = self.arena.stat_while(while_id) {
                    self.compile_stat_while(node.location, stat)
                } else {
                    Ok(())
                }
            }
            AstStatKind::Repeat(stat) => self.compile_stat_repeat(node.location, &stat),
            _ => self.compile_stat_other(stat_id, &node),
        }
    }
}
