use crate::enums::type_compiler::Type;
use crate::records::compiler::Compiler;
use crate::records::loop_jump::LoopJump;
use nux_luau_ast::records::ast_node::AstNode;
use nux_luau_ast::records::ast_stat::AstStat;
use nux_luau_ast::records::ast_stat_repeat::AstStatRepeat;
use nux_luau_common::enums::luau_opcode::LuauOpcode;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_stat_repeat(
        &mut self,
        stat: *mut AstStatRepeat,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        let stat_ref = unsafe { &*stat };

        let old_jumps = self.loop_jumps.len();
        let old_locals = self.local_stack.len();

        self.loops.push(crate::records::r#loop::Loop {
            local_offset: old_locals,
            local_offset_continue: old_locals,
            continue_used: core::ptr::null_mut(),
        });
        self.has_loops = true;

        let loop_label = self.bytecode.emit_label();

        let body = stat_ref.body;
        let body_stats = unsafe { (*body).body.as_slice() };

        let saved_reg_top = self.reg_top;

        let mut continue_validated = false;
        let mut condition_locals = 0;

        for (i, &body_stat) in body_stats.iter().enumerate() {
            self.compile_stat(body_stat)?;

            let local_len = self.local_stack.len();
            if let Some(curr_loop) = self.loops.last_mut() {
                curr_loop.local_offset_continue = local_len;
            }

            let continue_used = self
                .loops
                .last()
                .map_or(core::ptr::null_mut(), |l| l.continue_used);
            if !continue_used.is_null() && !continue_validated {
                self.validate_continue_until(
                    continue_used as *mut AstStat,
                    stat_ref.condition,
                    body,
                    i.saturating_add(1),
                )?;
                continue_validated = true;
                condition_locals = self.local_stack.len();
            }
        }

        if continue_validated {
            if let Some(&last_stat) = body_stats.last() {
                self.set_debug_line_end(last_stat as *mut AstNode);
            }

            self.close_locals(condition_locals);
            self.pop_locals(condition_locals);
        }

        let cont_label = self.bytecode.emit_label();
        let end_label;

        self.set_debug_line_ast_node(stat_ref.condition as *mut AstNode);

        if self.is_constant_true(stat_ref.condition) {
            self.close_locals(old_locals);
            end_label = self.bytecode.emit_label();
        } else {
            let mut skip_jump = Vec::new();
            self.compile_condition_value(
                stat_ref.condition,
                core::ptr::null(),
                &mut skip_jump,
                true,
            )?;

            self.close_locals(old_locals);

            let back_label = self.bytecode.emit_label();
            self.bytecode.emit_ad(LuauOpcode::LOP_JUMPBACK, 0, 0);

            let skip_label = self.bytecode.emit_label();
            self.close_locals(old_locals);

            end_label = self.bytecode.emit_label();

            self.patch_jump(stat as *mut AstNode, back_label, loop_label)?;
            self.patch_jumps(stat as *mut AstNode, &skip_jump, skip_label)?;
        }

        self.pop_locals(old_locals);

        self.patch_loop_jumps(stat as *mut AstNode, old_jumps, end_label, cont_label)?;
        self.loop_jumps.resize(
            old_jumps,
            LoopJump {
                r#type: Type::Break,
                label: 0,
            },
        );

        self.loops.pop();

        self.reg_top = saved_reg_top;
        Ok(())
    }
}
