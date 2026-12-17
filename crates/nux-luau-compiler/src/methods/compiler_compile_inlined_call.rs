use crate::enums::type_constant_folding::Type;
use crate::functions::analyze_builtins::analyze_builtins;
use crate::functions::fold_constants::fold_constants;
use crate::functions::undo_changes_constant_folding::undo_changes_dense_hash_map_ast_expr_constant_expr_constant_change_log;
use crate::functions::undo_changes_constant_folding_alt_b::undo_changes_dense_hash_map_ast_local_constant_local_constant_change_log;
use crate::records::compiler::Compiler;
use crate::records::constant::{Constant, ConstantData};
use crate::records::inline_arg::InlineArg;
use crate::records::inline_frame::InlineFrame;
use crate::records::variable::VarInit;
use alloc::vec::Vec;
use nux_luau_ast::arena::{ExprId, FuncId};
use nux_luau_ast::records::ast_expr::AstExprKind;
use nux_luau_ast::records::ast_expr_call::AstExprCall;
use nux_luau_ast::records::location::Location;
use nux_luau_common::enums::luau_opcode::LuauOpcode;

const K_INVALID_REG: u8 = 255;
const K_DEFAULT_ALLOC_PC: u32 = !0u32;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_inlined_call(
        &mut self,
        call_location: Location,
        expr_ref: &AstExprCall,
        func_id: FuncId,
        target: u8,
        target_count: u8,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        let Some(&func_ref) = self.arena.func(func_id) else {
            return Ok(());
        };
        let saved_reg_top = self.reg_top;
        let old_locals = self.local_stack.len();
        let func_args = self.arena.locals(func_ref.args);
        let func_body = func_ref.body;
        let expr_args = self.arena.exprs(expr_ref.args);
        let func_args_size = func_args.len();
        let expr_args_size = expr_args.len();

        let mut args: Vec<InlineArg> = Vec::with_capacity(func_args_size);

        // evaluate all arguments; note that we don't emit code for constant arguments (relying on constant folding)
        for (i, &var) in func_args.iter().enumerate() {
            let arg = expr_args.get(i).copied().unwrap_or(ExprId::NONE);

            if i.saturating_add(1) == expr_args_size
                && func_args_size > expr_args_size
                && self.is_expr_mult_ret(arg)
            {
                let tail: u32 = func_args_size
                    .saturating_sub(expr_args_size)
                    .saturating_add(1) as u32;
                let arg_loc = self.arena.expr_location(arg);
                let reg = self.alloc_reg_loc(arg_loc, tail)?;
                let allocpc = self.bytecode.get_debug_pc();

                match self.arena.expr(arg).map(|n| n.kind) {
                    Some(AstExprKind::Call(call_id)) => {
                        if let Some(&call_ref) = self.arena.expr_call(call_id) {
                            self.compile_expr_call(
                                arg, arg_loc, &call_ref, reg, tail as u8, true, false,
                            )?;
                        }
                    }
                    Some(AstExprKind::Varargs(_)) => {
                        self.compile_expr_varargs(arg_loc, reg, tail as u8, false);
                    }
                    _ => {
                        nux_luau_common::macros::luau_assert::LUAU_ASSERT!(
                            false,
                            "Unexpected expression type"
                        );
                    }
                }

                for (offset, &tail_local) in func_args.get(i..).unwrap_or(&[]).iter().enumerate() {
                    args.push(InlineArg {
                        local: tail_local,
                        reg: reg.wrapping_add(offset as u8),
                        value: Constant {
                            r#type: Type::Type_Unknown,
                            data: ConstantData::None,
                        },
                        allocpc,
                        init: VarInit::None,
                    });
                }
                break;
            } else if self.variables.find(&var).is_some_and(|vv| vv.written) {
                let loc = if arg.is_none() {
                    call_location
                } else {
                    self.arena.expr_location(arg)
                };
                let reg = self.alloc_reg_loc(loc, 1u32)?;
                let allocpc = self.bytecode.get_debug_pc();
                if arg.is_some() {
                    self.compile_expr_temp(arg, reg)?;
                } else {
                    self.bytecode.emit_abc(LuauOpcode::LOP_LOADNIL, reg, 0, 0);
                }
                args.push(InlineArg {
                    local: var,
                    reg,
                    value: Constant {
                        r#type: Type::Type_Unknown,
                        data: ConstantData::None,
                    },
                    allocpc,
                    init: VarInit::None,
                });
            } else if arg.is_none() {
                args.push(InlineArg {
                    local: var,
                    reg: K_INVALID_REG,
                    value: Constant {
                        r#type: Type::Type_Nil,
                        data: ConstantData::None,
                    },
                    allocpc: K_DEFAULT_ALLOC_PC,
                    init: VarInit::None,
                });
            } else if let Some(&cv) = self
                .constants
                .find(&arg)
                .filter(|cv| cv.r#type != Type::Type_Unknown)
            {
                args.push(InlineArg {
                    local: var,
                    reg: K_INVALID_REG,
                    value: cv,
                    allocpc: K_DEFAULT_ALLOC_PC,
                    init: VarInit::None,
                });
            } else {
                let le_local = self.get_expr_local(arg).map(|le| le.local);
                let lv_written =
                    le_local.and_then(|local| self.variables.find(&local).map(|v| v.written));
                let reg: i32 = match le_local {
                    Some(local_id) => self.get_local_reg(local_id),
                    None => -1,
                };
                if reg >= 0 && (lv_written.is_none() || lv_written == Some(false)) {
                    let lv_init = le_local
                        .and_then(|local| self.variables.find(&local))
                        .map_or(VarInit::None, |v| v.init);
                    args.push(InlineArg {
                        local: var,
                        reg: reg as u8,
                        value: Constant {
                            r#type: Type::Type_Unknown,
                            data: ConstantData::None,
                        },
                        allocpc: K_DEFAULT_ALLOC_PC,
                        init: lv_init,
                    });
                } else {
                    let temp = self.alloc_reg_expr(arg, 1u32)?;
                    let allocpc = self.bytecode.get_debug_pc();
                    self.compile_expr_temp(arg, temp)?;
                    args.push(InlineArg {
                        local: var,
                        reg: temp,
                        value: Constant {
                            r#type: Type::Type_Unknown,
                            data: ConstantData::None,
                        },
                        allocpc,
                        init: VarInit::from_expr(arg),
                    });
                }
            }
        }

        // evaluate extra expressions for side effects
        for &side in expr_args.get(func_args_size..).unwrap_or(&[]) {
            self.compile_expr_side(side)?;
        }

        // apply all evaluated arguments to the compiler state
        for arg in &args {
            if arg.value.r#type == Type::Type_Unknown {
                self.push_local(arg.local, arg.reg, arg.allocpc)?;
                if arg.init.is_some() {
                    if let Some(lv) = self.variables.find_mut(&arg.local) {
                        lv.init = arg.init;
                    }
                }
            } else {
                self.locstants.set(arg.local, arg.value);
            }
        }

        self.inline_frames.push(InlineFrame {
            func: func_id,
            local_offset: old_locals,
            target,
            target_count,
            return_jumps: Vec::new(),
        });

        analyze_builtins(
            self.arena,
            &mut self.inline_builtins,
            &self.globals,
            &self.variables,
            self.options,
            func_body,
            self.names,
        );

        if !self.inline_builtins.is_empty() {
            let entries: Vec<(ExprId, i32)> =
                self.inline_builtins.iter().map(|(k, v)| (*k, *v)).collect();
            for (call_expr, bfid) in entries {
                let builtin = self
                    .builtins
                    .get_or_insert(call_expr)
                    .copied()
                    .unwrap_or_default();
                if bfid != builtin {
                    self.inline_builtins_backup.set(call_expr, builtin);
                    self.builtins.set(call_expr, bfid);
                }
            }
            self.inline_builtins.clear();
        }

        self.expr_changes.clear();
        self.local_changes.clear();

        fold_constants(
            self.arena,
            &mut self.constants,
            &mut self.variables,
            &mut self.locstants,
            &mut self.const_strings,
            self.builtins_fold.then_some(&self.builtins),
            &self.builtins_fold_library_k,
            self.options.vector_precision == 1,
            self.options.library_member_constant_cb,
            func_body,
            self.names,
            &self.table_constants,
            Some(&mut self.expr_changes),
            Some(&mut self.local_changes),
        )
        .map_err(|e| self.abort_with_error(e))?;

        let mut terminates_early = false;
        let body_stats = self
            .arena
            .block(func_body)
            .map_or(&[][..], |b| self.arena.stats(b.body));
        for &stat in body_stats {
            self.compile_stat(stat)?;
            if self.always_terminates(stat) {
                terminates_early = true;
                if let Some(curr_frame) = self.inline_frames.last_mut() {
                    if let Some(&last_jump) = curr_frame.return_jumps.last() {
                        if last_jump == self.bytecode.emit_label().saturating_sub(1) {
                            self.bytecode.undo_emit(LuauOpcode::LOP_JUMP);
                            curr_frame.return_jumps.pop();
                        }
                    }
                }
                break;
            }
        }

        if !terminates_early {
            for t in 0..target_count {
                self.bytecode
                    .emit_abc(LuauOpcode::LOP_LOADNIL, target.wrapping_add(t), 0, 0);
            }
            self.close_locals(old_locals);
        }

        self.pop_locals(old_locals);
        let return_label = self.bytecode.emit_label();
        let return_jumps = self
            .inline_frames
            .pop()
            .map(|frame| frame.return_jumps)
            .unwrap_or_default();
        self.patch_jumps_loc(call_location, &return_jumps, return_label)?;

        // clean up constant state for future inlining attempts
        for &local in func_args {
            if let Some(var) = self.locstants.find_mut(&local) {
                var.r#type = Type::Type_Unknown;
            }
            if let Some(lv) = self.variables.find_mut(&local) {
                lv.init = VarInit::None;
            }
        }

        if !self.inline_builtins_backup.is_empty() {
            let entries: Vec<(ExprId, i32)> = self
                .inline_builtins_backup
                .iter()
                .map(|(k, v)| (*k, *v))
                .collect();
            for (call_expr, bfid) in entries {
                self.builtins.set(call_expr, bfid);
            }
            self.inline_builtins_backup.clear();
        }

        undo_changes_dense_hash_map_ast_expr_constant_expr_constant_change_log(
            &mut self.constants,
            &self.expr_changes,
        );
        undo_changes_dense_hash_map_ast_local_constant_local_constant_change_log(
            &mut self.locstants,
            &self.local_changes,
        );

        self.reg_top = saved_reg_top;
        Ok(())
    }
}
