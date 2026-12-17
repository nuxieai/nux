use crate::records::compiler::Compiler;
use alloc::vec::Vec;
use nux_luau_ast::arena::StatId;
use nux_luau_ast::records::ast_stat_while::AstStatWhile;
use nux_luau_ast::records::location::Location;
use nux_luau_common::enums::luau_opcode::LuauOpcode;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_stat_while(
        &mut self,
        location: Location,
        stat_ref: &AstStatWhile,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        // Optimization: condition is always false => there's no loop!
        if self.is_constant_false(stat_ref.condition) {
            return Ok(());
        }

        let old_jumps = self.loop_jumps.len();
        let old_locals = self.local_stack.len();

        self.loops.push(crate::records::r#loop::Loop {
            local_offset: old_locals,
            local_offset_continue: old_locals,
            continue_used: StatId::NONE,
        });
        self.has_loops = true;

        let loop_label = self.bytecode.emit_label();

        let mut else_jump = Vec::new();
        self.compile_condition_value(stat_ref.condition, None, &mut else_jump, false)?;

        self.compile_stat_block(stat_ref.body)?;

        let cont_label = self.bytecode.emit_label();
        let back_label = self.bytecode.emit_label();

        self.set_debug_line_location(&location);

        // Note: this is using JUMPBACK, not JUMP, since JUMPBACK is interruptable and we want all loops to have at least one interruptable instruction
        self.bytecode.emit_ad(LuauOpcode::LOP_JUMPBACK, 0, 0);

        let end_label = self.bytecode.emit_label();

        self.patch_jump_loc(location, back_label, loop_label)?;
        self.patch_jumps_loc(location, &else_jump, end_label)?;

        self.patch_loop_jumps(location, old_jumps, end_label, cont_label)?;
        self.loop_jumps.resize(
            old_jumps,
            crate::records::loop_jump::LoopJump {
                r#type: crate::enums::type_compiler::Type::Break,
                label: 0,
            },
        );

        self.loops.pop();

        Ok(())
    }
}
