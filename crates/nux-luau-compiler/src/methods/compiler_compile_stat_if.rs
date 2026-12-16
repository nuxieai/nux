use crate::enums::type_compiler::Type;
use crate::records::compiler::Compiler;
use crate::records::loop_jump::LoopJump;
use nux_luau_ast::records::ast_expr_binary::AstExprBinary;
use nux_luau_ast::records::ast_expr_binary::AstExprBinary_Op;
use nux_luau_ast::records::ast_stat::AstStat;
use nux_luau_ast::records::ast_stat_block::AstStatBlock;
use nux_luau_ast::records::ast_stat_continue::AstStatContinue;
use nux_luau_ast::records::ast_stat_if::AstStatIf;
use nux_luau_ast::rtti::ast_node_as;
use nux_luau_common::enums::luau_opcode::LuauOpcode;

impl<'a, 'enc> Compiler<'a, 'enc> {
    #[inline(never)]
    fn compile_stat_if_loop_jump(
        &mut self,
        condition: *mut nux_luau_ast::records::ast_expr::AstExpr,
        jump_type: Type,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        let mut else_jump = Vec::new();
        self.compile_condition_value(condition, core::ptr::null(), &mut else_jump, true)?;
        for jump in else_jump {
            self.loop_jumps.push(LoopJump {
                r#type: jump_type,
                label: jump,
            });
        }
        Ok(())
    }

    pub fn compile_stat_if(
        &mut self,
        stat: *mut AstStatIf,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        unsafe {
            let stat = &*stat;

            if self.is_constant_false(stat.condition) {
                if !stat.elsebody.is_null() {
                    self.compile_stat(stat.elsebody)?;
                }
                return Ok(());
            }

            let cand = ast_node_as::<AstExprBinary>(
                stat.condition as *mut nux_luau_ast::records::ast_node::AstNode,
            );
            if !cand.is_null() {
                let cand = &*cand;
                if cand.op == AstExprBinary_Op::And && self.is_constant_false(cand.right) {
                    self.compile_expr_side(cand.left)?;
                    if !stat.elsebody.is_null() {
                        self.compile_stat(stat.elsebody)?;
                    }
                    return Ok(());
                }
            }

            if stat.elsebody.is_null()
                && self.is_stat_break(stat.thenbody as *mut AstStat)
                && self
                    .loops
                    .last()
                    .is_some_and(|l| !self.are_locals_captured(l.local_offset))
            {
                return self.compile_stat_if_loop_jump(stat.condition, Type::Break);
            }

            let continue_statement = self.extract_stat_continue(stat.thenbody);
            if stat.elsebody.is_null()
                && !continue_statement.is_null()
                && self
                    .loops
                    .last()
                    .is_some_and(|l| !self.are_locals_captured(l.local_offset_continue))
            {
                if let Some(l) = self.loops.last_mut() {
                    if l.continue_used.is_null() {
                        l.continue_used = continue_statement;
                    }
                }
                return self.compile_stat_if_loop_jump(stat.condition, Type::Continue);
            }

            let mut else_jump = Vec::new();
            self.compile_condition_value(stat.condition, core::ptr::null(), &mut else_jump, false)?;
            self.compile_stat(stat.thenbody as *mut AstStat)?;

            if !stat.elsebody.is_null() && !else_jump.is_empty() {
                if self.always_terminates(stat.thenbody as *mut AstStat) {
                    let else_label = self.bytecode.emit_label();
                    self.compile_stat(stat.elsebody)?;
                    self.patch_jumps(
                        stat as *const AstStatIf as *mut nux_luau_ast::records::ast_node::AstNode,
                        &else_jump,
                        else_label,
                    )?;
                } else {
                    let then_label = self.bytecode.emit_label();
                    self.bytecode.emit_ad(LuauOpcode::LOP_JUMP, 0, 0);
                    let else_label = self.bytecode.emit_label();
                    self.compile_stat(stat.elsebody)?;
                    let end_label = self.bytecode.emit_label();
                    self.patch_jumps(
                        stat as *const AstStatIf as *mut nux_luau_ast::records::ast_node::AstNode,
                        &else_jump,
                        else_label,
                    )?;
                    self.patch_jump(
                        stat as *const AstStatIf as *mut nux_luau_ast::records::ast_node::AstNode,
                        then_label,
                        end_label,
                    )?;
                }
            } else {
                let end_label = self.bytecode.emit_label();
                self.patch_jumps(
                    stat as *const AstStatIf as *mut nux_luau_ast::records::ast_node::AstNode,
                    &else_jump,
                    end_label,
                )?;
            }
        }

        Ok(())
    }
}
