use crate::records::compiler::Compiler;
use nux_luau_ast::arena::StatId;
use nux_luau_ast::records::ast_stat_for::AstStatFor;
use nux_luau_ast::records::location::Location;
use nux_luau_common::enums::luau_opcode::LuauOpcode;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_stat_for(
        &mut self,
        stat_id: StatId,
        location: Location,
        stat_ref: &AstStatFor,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        let saved_reg_top = self.reg_top;

        if self.options.optimization_level >= 2
            && self.is_constant(stat_ref.to)
            && self.is_constant(stat_ref.from)
            && (stat_ref.step.is_null() || self.is_constant(stat_ref.step))
            && self.try_compile_unrolled_for(
                stat_id,
                location,
                stat_ref,
                nux_luau_common::FInt::LuauCompileLoopUnrollThreshold.get(),
                nux_luau_common::FInt::LuauCompileLoopUnrollThresholdMaxBoost.get(),
            )?
        {
            self.reg_top = saved_reg_top;
            return Ok(());
        }

        let old_locals = self.local_stack.len();
        let old_jumps = self.loop_jumps.len();

        self.loops.push(crate::records::r#loop::Loop {
            local_offset: old_locals,
            local_offset_continue: old_locals,
            continue_used: StatId::NONE,
        });
        self.has_loops = true;

        let regs = self.alloc_reg_loc(location, 3)?;
        let varregallocpc = self.bytecode.get_debug_pc();
        let regs_1 = regs.wrapping_add(1);
        let regs_2 = regs.wrapping_add(2);
        let mut varreg = regs_2;

        if let Some(il) = self.variables.find(&stat_ref.var) {
            if il.written {
                varreg = self.alloc_reg_loc(location, 1)?;
            }
        }

        self.compile_expr_temp(stat_ref.from, regs_2)?;
        self.compile_expr_temp(stat_ref.to, regs)?;

        if !stat_ref.step.is_null() {
            self.compile_expr_temp(stat_ref.step, regs_1)?;
        } else {
            self.bytecode.emit_abc(LuauOpcode::LOP_LOADN, regs_1, 1, 0);
        }

        let for_label = self.bytecode.emit_label();
        self.bytecode.emit_ad(LuauOpcode::LOP_FORNPREP, regs, 0);
        let loop_label = self.bytecode.emit_label();

        if varreg != regs_2 {
            self.bytecode
                .emit_abc(LuauOpcode::LOP_MOVE, varreg, regs_2, 0);
        }

        self.push_local(stat_ref.var, varreg, varregallocpc)?;
        self.compile_stat_block(stat_ref.body)?;

        self.close_locals(old_locals);
        self.pop_locals(old_locals);
        self.set_debug_line_location(&location);

        let cont_label = self.bytecode.emit_label();
        let back_label = self.bytecode.emit_label();
        self.bytecode.emit_ad(LuauOpcode::LOP_FORNLOOP, regs, 0);
        let end_label = self.bytecode.emit_label();

        self.patch_jump_loc(location, for_label, end_label)?;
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
