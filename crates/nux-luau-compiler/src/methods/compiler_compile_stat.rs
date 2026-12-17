use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_node::AstNode;
use nux_luau_ast::records::ast_stat::AstStat;
use nux_luau_ast::records::ast_stat_assign::AstStatAssign;
use nux_luau_ast::records::ast_stat_block::AstStatBlock;
use nux_luau_ast::records::ast_stat_break::AstStatBreak;
use nux_luau_ast::records::ast_stat_class::AstStatClass;
use nux_luau_ast::records::ast_stat_compound_assign::AstStatCompoundAssign;
use nux_luau_ast::records::ast_stat_continue::AstStatContinue;
use nux_luau_ast::records::ast_stat_for::AstStatFor;
use nux_luau_ast::records::ast_stat_for_in::AstStatForIn;
use nux_luau_ast::records::ast_stat_function::AstStatFunction;
use nux_luau_ast::records::ast_stat_if::AstStatIf;
use nux_luau_ast::records::ast_stat_local::AstStatLocal;
use nux_luau_ast::records::ast_stat_local_function::AstStatLocalFunction;
use nux_luau_ast::records::ast_stat_repeat::AstStatRepeat;
use nux_luau_ast::records::ast_stat_return::AstStatReturn;
use nux_luau_ast::records::ast_stat_while::AstStatWhile;
use nux_luau_ast::rtti;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a, 'enc> Compiler<'a, 'enc> {
    #[inline(never)]
    fn compile_stat_block(
        &mut self,
        stat: *mut AstStatBlock,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        unsafe {
            let saved_reg_top = self.reg_top;
            let old_locals = self.local_stack.len();
            if nux_luau_common::FFlag::LuauExportValueSyntax.get() {
                self.block_depth = self.block_depth.saturating_add(1);
            }
            for i in 0..(*stat).body.size {
                let body_stat = *(*stat).body.data.add(i);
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
        }
        Ok(())
    }

    #[inline(never)]
    fn compile_stat_other(
        &mut self,
        node: *mut AstStat,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        unsafe {
            if rtti::ast_node_is::<AstStatBreak>(&*(node as *mut AstNode)) {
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
                return Ok(());
            }

            let stat = rtti::ast_node_as::<AstStatContinue>(node as *mut AstNode);
            if !stat.is_null() {
                LUAU_ASSERT!(!self.loops.is_empty());
                if let Some(l) = self.loops.last_mut() {
                    if l.continue_used.is_null() {
                        l.continue_used = stat as *mut _;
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
                return Ok(());
            }

            let stat = rtti::ast_node_as::<AstStatReturn>(node as *mut AstNode);
            if !stat.is_null() {
                if self.options.optimization_level >= 2 && !self.inline_frames.is_empty() {
                    self.compile_inline_return(stat, false)?;
                } else {
                    self.compile_stat_return(stat)?;
                }
                return Ok(());
            }

            let stat = rtti::ast_node_as::<nux_luau_ast::records::ast_stat_expr::AstStatExpr>(
                node as *mut AstNode,
            );
            if !stat.is_null() {
                let expr = rtti::ast_node_as::<nux_luau_ast::records::ast_expr_call::AstExprCall>(
                    (*stat).expr as *mut AstNode,
                );
                if !expr.is_null() {
                    self.compile_expr_call(expr, self.reg_top as u8, 0, false, false)?;
                } else {
                    self.compile_expr_side((*stat).expr)?;
                }
                return Ok(());
            }

            let stat = rtti::ast_node_as::<AstStatLocal>(node as *mut AstNode);
            if !stat.is_null() {
                if nux_luau_common::FFlag::LuauExportValueSyntax.get() {
                    let stat_vars = self.arena.locals((*stat).vars);
                    for &var in stat_vars {
                        self.check_exported_local(var, &(*stat).base.base.location)?;
                    }
                }
                self.compile_stat_local(stat)?;
                return Ok(());
            }

            let stat = rtti::ast_node_as::<AstStatFor>(node as *mut AstNode);
            if !stat.is_null() {
                self.compile_stat_for(stat)?;
                return Ok(());
            }

            let stat = rtti::ast_node_as::<AstStatForIn>(node as *mut AstNode);
            if !stat.is_null() {
                self.compile_stat_for_in(stat)?;
                return Ok(());
            }

            let stat = rtti::ast_node_as::<AstStatAssign>(node as *mut AstNode);
            if !stat.is_null() {
                self.compile_stat_assign(stat)?;
                return Ok(());
            }

            let stat = rtti::ast_node_as::<AstStatCompoundAssign>(node as *mut AstNode);
            if !stat.is_null() {
                self.compile_stat_compound_assign(stat)?;
                return Ok(());
            }

            let stat = rtti::ast_node_as::<AstStatFunction>(node as *mut AstNode);
            if !stat.is_null() {
                self.compile_stat_function(stat)?;
                return Ok(());
            }

            let stat = rtti::ast_node_as::<AstStatLocalFunction>(node as *mut AstNode);
            if !stat.is_null() {
                let stat_name = (*stat).name;
                let stat_name_local = self.arena.local(stat_name);
                if nux_luau_common::FFlag::LuauExportValueSyntax.get()
                    && !nux_luau_common::FFlag::LuauOptimizeExportTable.get()
                    && stat_name_local.is_some_and(|local| local.is_exported)
                {
                    if let Some(local) = stat_name_local {
                        self.check_exported_local(stat_name, &(*stat).base.base.location)?;

                        self.ensure_export_table(stat as *mut AstNode)?;

                        let saved_reg_top = self.reg_top;
                        let var = self.alloc_reg(stat as *mut AstNode, 1)?;
                        self.compile_expr_function((*stat).func, var)?;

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

                        let table_reg = self.get_export_table_reg(stat as *mut AstNode)?;
                        self.bytecode
                            .emit_abc(LuauOpcode::LOP_SETTABLEKS, var, table_reg, hash);
                        self.bytecode.emit_aux(cid as u32);
                        self.reg_top = saved_reg_top;
                    }
                } else {
                    // kDefaultAllocPc sentinel (push_local treats !0 as "use debugpc").
                    let var = self.alloc_reg(stat as *mut AstNode, 1)?;

                    self.push_local(stat_name, var, !0u32)?;
                    self.compile_expr_function((*stat).func, var)?;

                    // We *have* to pushLocal before compiling the function (it may refer
                    // to the local as an upvalue), but that means the local's debugpc is
                    // an instruction before its value is established; fix it up afterwards.
                    let debugpc = self.bytecode.get_debug_pc();
                    if let Some(local) = self.locals.get_or_insert(stat_name) {
                        local.debugpc = debugpc;
                    }
                }
                return Ok(());
            }

            if nux_luau_common::FFlag::DebugLuauUserDefinedClasses.get() {
                let stat = rtti::ast_node_as::<AstStatClass>(node as *mut AstNode);
                if !stat.is_null() {
                    self.compile_class_declaration(stat)?;
                }
            }
        }

        Ok(())
    }

    pub fn compile_stat(
        &mut self,
        node: *mut AstStat,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        unsafe {
            self.set_debug_line_ast_node(node as *mut AstNode);
            if self.options.coverage_level >= 1 && self.needs_coverage(node as *mut AstNode) {
                self.bytecode.emit_abc(LuauOpcode::LOP_COVERAGE, 0, 0, 0);
            }

            let stat = rtti::ast_node_as::<AstStatBlock>(node as *mut AstNode);
            if !stat.is_null() {
                return self.compile_stat_block(stat);
            }

            let stat = rtti::ast_node_as::<AstStatIf>(node as *mut AstNode);
            if !stat.is_null() {
                return self.compile_stat_if(stat);
            }

            let stat = rtti::ast_node_as::<AstStatWhile>(node as *mut AstNode);
            if !stat.is_null() {
                return self.compile_stat_while(stat);
            }

            let stat = rtti::ast_node_as::<AstStatRepeat>(node as *mut AstNode);
            if !stat.is_null() {
                return self.compile_stat_repeat(stat);
            }
        }

        self.compile_stat_other(node)
    }
}
