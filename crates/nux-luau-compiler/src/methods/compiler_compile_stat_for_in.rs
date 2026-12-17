use crate::records::compiler::Compiler;
use nux_luau_ast::arena::StatId;
use nux_luau_ast::records::ast_expr::AstExprKind;
use nux_luau_ast::records::ast_stat_for_in::AstStatForIn;
use nux_luau_ast::records::location::Location;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_stat_for_in(
        &mut self,
        location: Location,
        stat_ref: &AstStatForIn,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        let stat_vars = self.arena.locals(stat_ref.vars);
        let saved_reg_top = self.reg_top;

        let old_locals = self.local_stack.len();
        let old_jumps = self.loop_jumps.len();

        self.loops.push(crate::records::r#loop::Loop {
            local_offset: old_locals,
            local_offset_continue: old_locals,
            continue_used: StatId::NONE,
        });
        self.has_loops = true;

        let regs = self.alloc_reg_loc(location, 3)?;

        self.compile_expr_list_temp(stat_ref.values, regs, 3, true)?;

        let vars = self.alloc_reg_loc(location, core::cmp::max(stat_vars.len() as u32, 2))?;
        LUAU_ASSERT!(vars == regs.wrapping_add(3));
        let vars_alloc_pc = self.bytecode.get_debug_pc();

        let mut skip_op = LuauOpcode::LOP_FORGPREP;

        if self.options.optimization_level >= 1 && stat_vars.len() <= 2 {
            let values = self.arena.exprs(stat_ref.values);
            if let &[first_val] = values {
                if let Some(AstExprKind::Call(call_id)) = self.arena.expr(first_val).map(|n| n.kind)
                {
                    if let Some(call) = self.arena.expr_call(call_id) {
                        // C++ passes the CALL's `func` (the `ipairs`/`pairs` reference),
                        // NOT the call expression itself, to getBuiltin.
                        let builtin = crate::functions::get_builtin::get_builtin(
                            self.arena,
                            call.func,
                            &self.globals,
                            &self.variables,
                        );

                        if builtin.is_global(self.names, "ipairs") {
                            skip_op = LuauOpcode::LOP_FORGPREP_INEXT;
                        } else if builtin.is_global(self.names, "pairs") {
                            skip_op = LuauOpcode::LOP_FORGPREP_NEXT;
                        }
                    }
                }
            } else if let &[first_val, _] = values {
                if !self.getfenv_used && !self.setfenv_used {
                    let builtin = crate::functions::get_builtin::get_builtin(
                        self.arena,
                        first_val,
                        &self.globals,
                        &self.variables,
                    );

                    if builtin.is_global(self.names, "next") {
                        skip_op = LuauOpcode::LOP_FORGPREP_NEXT;
                    }
                }
            }
        }

        let skip_label = self.bytecode.emit_label();

        self.bytecode.emit_ad(skip_op, regs, 0);

        let loop_label = self.bytecode.emit_label();

        for (i, &var_id) in stat_vars.iter().enumerate() {
            self.push_local(var_id, vars.wrapping_add(i as u8), vars_alloc_pc)?;
        }

        self.compile_stat_block(stat_ref.body)?;

        self.close_locals(old_locals);
        self.pop_locals(old_locals);

        self.set_debug_line_location(&location);

        let cont_label = self.bytecode.emit_label();
        let back_label = self.bytecode.emit_label();

        self.bytecode.emit_ad(LuauOpcode::LOP_FORGLOOP, regs, 0);
        self.bytecode.emit_aux(
            if skip_op == LuauOpcode::LOP_FORGPREP_INEXT {
                0x80000000
            } else {
                0
            } | stat_vars.len() as u32,
        );

        let end_label = self.bytecode.emit_label();

        self.patch_jump_loc(location, skip_label, back_label)?;
        self.patch_jump_loc(location, back_label, loop_label)?;

        self.patch_loop_jumps(location, old_jumps, end_label, cont_label)?;
        self.loop_jumps.resize(
            old_jumps,
            crate::records::loop_jump::LoopJump {
                r#type: crate::enums::type_compiler::Type::Break,
                label: 0,
            },
        );

        self.loops.pop();
        self.reg_top = saved_reg_top;

        Ok(())
    }
}
