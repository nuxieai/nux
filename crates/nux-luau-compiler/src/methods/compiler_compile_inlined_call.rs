use crate::enums::type_constant_folding::Type;
use crate::functions::analyze_builtins::analyze_builtins;
use crate::functions::fold_constants::fold_constants;
use crate::functions::undo_changes_constant_folding::undo_changes_dense_hash_map_ast_expr_constant_expr_constant_change_log;
use crate::functions::undo_changes_constant_folding_alt_b::undo_changes_dense_hash_map_ast_local_constant_local_constant_change_log;
use crate::records::compiler::Compiler;
use crate::records::constant::{Constant, ConstantData};
use crate::records::inline_arg::InlineArg;
use crate::records::inline_frame::InlineFrame;
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_expr_call::AstExprCall;
use nux_luau_ast::records::ast_expr_function::AstExprFunction;
use nux_luau_ast::records::ast_expr_varargs::AstExprVarargs;
use nux_luau_ast::records::ast_local::AstLocal;
use nux_luau_ast::records::ast_node::AstNode;
use nux_luau_common::enums::luau_opcode::LuauOpcode;

const K_INVALID_REG: u8 = 255;
const K_DEFAULT_ALLOC_PC: u32 = !0u32;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_inlined_call(
        &mut self,
        expr: *mut AstExprCall,
        func: *mut AstExprFunction,
        target: u8,
        target_count: u8,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        let mut _rs = self.reg_scope_compiler();
        let old_locals = self.local_stack.len();
        let (func_args, func_body) = unsafe { ((*func).args.as_slice(), (*func).body) };
        let expr_args = unsafe { (*expr).args.as_slice() };
        let func_args_size = func_args.len();
        let expr_args_size = expr_args.len();

        let mut args: Vec<InlineArg> = Vec::with_capacity(func_args_size);

        // evaluate all arguments; note that we don't emit code for constant arguments (relying on constant folding)
        for (i, &var) in func_args.iter().enumerate() {
            let arg: *mut AstExpr = expr_args.get(i).copied().unwrap_or(core::ptr::null_mut());

            if i.saturating_add(1) == expr_args_size
                && func_args_size > expr_args_size
                && self.is_expr_mult_ret(arg)
            {
                let tail: u32 = func_args_size
                    .saturating_sub(expr_args_size)
                    .saturating_add(1) as u32;
                let reg = self.alloc_reg(arg as *mut AstNode, tail)?;
                let allocpc = self.bytecode.get_debug_pc();

                let call =
                    unsafe { nux_luau_ast::rtti::ast_node_as::<AstExprCall>(arg as *mut AstNode) };
                if !call.is_null() {
                    self.compile_expr_call(call, reg, tail as u8, true, false)?;
                } else {
                    let va = unsafe {
                        nux_luau_ast::rtti::ast_node_as::<AstExprVarargs>(arg as *mut AstNode)
                    };
                    if !va.is_null() {
                        self.compile_expr_varargs(va, reg, tail as u8, false);
                    } else {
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
                            string_length: 0,
                            data: ConstantData::None,
                        },
                        allocpc,
                        init: core::ptr::null_mut(),
                    });
                }
                break;
            } else if self.variables.find(&var).is_some_and(|vv| vv.written) {
                let reg = self.alloc_reg(arg as *mut AstNode, 1u32)?;
                let allocpc = self.bytecode.get_debug_pc();
                if !arg.is_null() {
                    self.compile_expr_temp(arg, reg)?;
                } else {
                    self.bytecode.emit_abc(LuauOpcode::LOP_LOADNIL, reg, 0, 0);
                }
                args.push(InlineArg {
                    local: var,
                    reg,
                    value: Constant {
                        r#type: Type::Type_Unknown,
                        string_length: 0,
                        data: ConstantData::None,
                    },
                    allocpc,
                    init: core::ptr::null_mut(),
                });
            } else if arg.is_null() {
                args.push(InlineArg {
                    local: var,
                    reg: K_INVALID_REG,
                    value: Constant {
                        r#type: Type::Type_Nil,
                        string_length: 0,
                        data: ConstantData::None,
                    },
                    allocpc: K_DEFAULT_ALLOC_PC,
                    init: core::ptr::null_mut(),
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
                    init: core::ptr::null_mut(),
                });
            } else {
                let le = self.get_expr_local(arg);
                let lv_written = if !le.is_null() {
                    let local = unsafe { (*le).local };
                    self.variables.find(&local).map(|v| v.written)
                } else {
                    None
                };
                let reg: i32 = if !le.is_null() {
                    self.get_expr_local_reg(le as *mut AstExpr)
                } else {
                    -1
                };
                if reg >= 0 && (lv_written.is_none() || lv_written == Some(false)) {
                    let lv_init = if !le.is_null() {
                        let local = unsafe { (*le).local };
                        self.variables
                            .find(&local)
                            .map_or(core::ptr::null_mut(), |v| v.init)
                    } else {
                        core::ptr::null_mut()
                    };
                    args.push(InlineArg {
                        local: var,
                        reg: reg as u8,
                        value: Constant {
                            r#type: Type::Type_Unknown,
                            string_length: 0,
                            data: ConstantData::None,
                        },
                        allocpc: K_DEFAULT_ALLOC_PC,
                        init: lv_init,
                    });
                } else {
                    let temp = self.alloc_reg(arg as *mut AstNode, 1u32)?;
                    let allocpc = self.bytecode.get_debug_pc();
                    self.compile_expr_temp(arg, temp)?;
                    args.push(InlineArg {
                        local: var,
                        reg: temp,
                        value: Constant {
                            r#type: Type::Type_Unknown,
                            string_length: 0,
                            data: ConstantData::None,
                        },
                        allocpc,
                        init: arg,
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
                if !arg.init.is_null() {
                    if let Some(lv) = self.variables.find_mut(&arg.local) {
                        lv.init = arg.init;
                    }
                }
            } else {
                *self.locstants.get_or_insert(arg.local) = arg.value;
            }
        }

        self.inline_frames.push(InlineFrame {
            func,
            local_offset: old_locals,
            target,
            target_count,
            return_jumps: Vec::new(),
        });

        analyze_builtins(
            &mut self.inline_builtins,
            &self.globals,
            &self.variables,
            &self.options,
            func_body as *mut AstNode,
            self.names,
        );

        if !self.inline_builtins.is_empty() {
            let entries: Vec<(*mut AstExprCall, i32)> =
                self.inline_builtins.iter().map(|(k, v)| (*k, *v)).collect();
            for (call_expr, bfid) in entries {
                let builtin = *self.builtins.get_or_insert(call_expr);
                if bfid != builtin {
                    *self.inline_builtins_backup.get_or_insert(call_expr) = builtin;
                    *self.builtins.get_or_insert(call_expr) = bfid;
                }
            }
            self.inline_builtins.clear();
        }

        self.expr_changes.clear();
        self.local_changes.clear();

        fold_constants(
            &mut self.constants,
            &mut self.variables,
            &mut self.locstants,
            self.builtins_fold.then_some(&self.builtins),
            self.builtins_fold_library_k,
            self.options.vector_precision == 1,
            self.options.library_member_constant_cb,
            func_body as *mut AstNode,
            self.names,
            &self.table_constants,
            Some(&mut self.expr_changes),
            Some(&mut self.local_changes),
        )
        .map_err(|e| self.abort_with_error(e))?;

        let mut terminates_early = false;
        let body_stats = unsafe { (*func_body).body.as_slice() };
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
        let mut return_jumps = self
            .inline_frames
            .pop()
            .map(|frame| frame.return_jumps)
            .unwrap_or_default();
        self.patch_jumps(expr as *mut AstNode, &return_jumps, return_label)?;

        // clean up constant state for future inlining attempts
        for &local in func_args {
            if let Some(var) = self.locstants.find_mut(&local) {
                var.r#type = Type::Type_Unknown;
            }
            if let Some(lv) = self.variables.find_mut(&local) {
                lv.init = core::ptr::null_mut();
            }
        }

        if !self.inline_builtins_backup.is_empty() {
            let entries: Vec<(*mut AstExprCall, i32)> = self
                .inline_builtins_backup
                .iter()
                .map(|(k, v)| (*k, *v))
                .collect();
            for (call_expr, bfid) in entries {
                *self.builtins.get_or_insert(call_expr) = bfid;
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

        Ok(())
    }
}
