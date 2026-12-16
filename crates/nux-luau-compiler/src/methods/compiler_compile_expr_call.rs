use crate::functions::get_builtin::get_builtin;
use crate::functions::get_builtin_info::get_builtin_info;
use crate::functions::sref_compiler::with_ast_name_bytes;
use crate::records::builtin_info::BuiltinInfo;
use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_expr_call::AstExprCall;
use nux_luau_ast::records::ast_expr_index_name::AstExprIndexName;
use nux_luau_ast::records::ast_node::AstNode;
use nux_luau_bytecode::methods::bytecode_builder_get_string_hash::bytecode_builder_get_string_hash_bytes;
use nux_luau_common::enums::luau_builtin_function::LuauBuiltinFunction;
use nux_luau_common::enums::luau_bytecode_type::LuauBytecodeType;
use nux_luau_common::enums::luau_feedback_type::LuauFeedbackType;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_expr_call(
        &mut self,
        expr: *mut AstExprCall,
        target: u8,
        target_count: u8,
        target_top: bool,
        mult_ret: bool,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        let expr_ref = unsafe { &*expr };
        let args = expr_ref.args.as_slice();
        LUAU_ASSERT!(target_count < 255);
        LUAU_ASSERT!(
            !target_top
                || u32::from(target).saturating_add(u32::from(target_count)) == self.reg_top
        );

        self.set_debug_line_ast_node(expr as *mut _);

        if self.options.optimization_level >= 2 && !expr_ref.self_ {
            let func = self.get_function_expr(expr_ref.func);
            let fi = if !func.is_null() {
                self.functions.find(&func)
            } else {
                None
            };

            if fi.is_some_and(|f| f.can_inline)
                && self.try_compile_inlined_call(
                    expr,
                    func,
                    target,
                    target_count,
                    mult_ret,
                    nux_luau_common::FInt::LuauCompileInlineThreshold.get(),
                    nux_luau_common::FInt::LuauCompileInlineThresholdMaxBoost.get(),
                    nux_luau_common::FInt::LuauCompileInlineDepth.get(),
                )?
            {
                return Ok(());
            }
        }

        let saved_reg_top = self.reg_top;
        'reg_scope: {
            let reg_count = 1usize
                .saturating_add(usize::from(expr_ref.self_))
                .saturating_add(args.len())
                .max(usize::from(target_count));
            let regs = if target_top {
                self.alloc_reg(
                    expr as *mut _,
                    reg_count.saturating_sub(usize::from(target_count)) as u32,
                )?
                .wrapping_sub(target_count)
            } else {
                self.alloc_reg(expr as *mut _, reg_count as u32)?
            };

            let mut selfreg = 0u8;
            let mut bfid = -1;

            if self.options.optimization_level >= 1 && !expr_ref.self_ {
                if let Some(&id) = self.builtins.find(&expr) {
                    if id != LuauBuiltinFunction::LBF_NONE as i32 {
                        bfid = id;
                    }
                }
            }

            if bfid >= 0 && self.bytecode.needs_debug_remarks() {
                let builtin = get_builtin(expr_ref.func, &self.globals, &self.variables);
                let last_mult = args.last().is_some_and(|&a| self.is_expr_mult_ret(a));
                if !builtin.empty() {
                    let argc = args.len() as i32;
                    let suffix = if last_mult { "+" } else { "" };
                    let method = unsafe { core::ffi::CStr::from_ptr(builtin.method.value) }
                        .to_str()
                        .unwrap_or("");
                    if builtin.object.value.is_null() {
                        self.bytecode.add_debug_remark(format_args!(
                            "builtin {}/{}{}",
                            method, argc, suffix
                        ));
                    } else {
                        let object = unsafe { core::ffi::CStr::from_ptr(builtin.object.value) }
                            .to_str()
                            .unwrap_or("");
                        self.bytecode.add_debug_remark(format_args!(
                            "builtin {}.{}/{}{}",
                            object, method, argc, suffix
                        ));
                    }
                }
            }

            if bfid == LuauBuiltinFunction::LBF_SELECT_VARARG as i32 {
                // Optimization: compile select(_, ...) as FASTCALL1; only for single-return
                // expressions. Otherwise fall back to a regular call (bfid = -1).
                if !mult_ret && target_count == 1 {
                    self.compile_expr_select_vararg(
                        expr,
                        target,
                        target_count,
                        target_top,
                        mult_ret,
                        regs,
                    )?;
                    break 'reg_scope;
                } else {
                    bfid = -1;
                }
            }

            if bfid == LuauBuiltinFunction::LBF_BIT32_EXTRACT as i32 {
                if let [_, arg1, arg2] = *args {
                    if self.is_constant(arg1) && self.is_constant(arg2) {
                        let fc = self.get_constant(arg1);
                        let wc = self.get_constant(arg2);
                        let fi = if fc.r#type
                            == crate::enums::type_constant_folding::Type::Type_Number
                        {
                            fc.data.as_number() as i32
                        } else {
                            -1
                        };
                        let wi = if wc.r#type
                            == crate::enums::type_constant_folding::Type::Type_Number
                        {
                            wc.data.as_number() as i32
                        } else {
                            -1
                        };
                        if fi >= 0 && wi > 0 && fi.checked_add(wi).is_some_and(|sum| sum <= 32) {
                            let fwp = fi | (wi.saturating_sub(1) << 5);
                            let cid = self.bytecode.add_constant_number(f64::from(fwp));
                            if cid >= 0 {
                                self.compile_expr_fastcall_n(
                                    expr,
                                    target,
                                    target_count,
                                    target_top,
                                    mult_ret,
                                    regs,
                                    LuauBuiltinFunction::LBF_BIT32_EXTRACTK as i32,
                                    cid,
                                )?;
                                break 'reg_scope;
                            }
                        }
                    }
                }
            }

            let mut max_fastcall_args = 2;
            if bfid >= 0 && args.len() == 3 {
                for &arg in args {
                    if self.get_expr_local_reg(arg) >= 0 {
                        max_fastcall_args = 3;
                        break;
                    }
                }
            }

            if bfid >= 0 && (1..=max_fastcall_args).contains(&args.len()) {
                let last_is_mult = args.last().is_some_and(|&a| self.is_expr_mult_ret(a));
                if !last_is_mult {
                    self.compile_expr_fastcall_n(
                        expr,
                        target,
                        target_count,
                        target_top,
                        mult_ret,
                        regs,
                        bfid,
                        -1,
                    )?;
                    break 'reg_scope;
                } else if self.options.optimization_level >= 2 {
                    let info = get_builtin_info(bfid);
                    if args.len() as i32 == info.params
                        && (info.flags & BuiltinInfo::Flag_NoneSafe) != 0
                    {
                        self.compile_expr_fastcall_n(
                            expr,
                            target,
                            target_count,
                            target_top,
                            mult_ret,
                            regs,
                            bfid,
                            -1,
                        )?;
                        break 'reg_scope;
                    }
                }
            }

            if expr_ref.self_ {
                let fi_expr = unsafe {
                    let fi = nux_luau_ast::rtti::ast_node_as::<AstExprIndexName>(
                        expr_ref.func as *mut AstNode,
                    );
                    LUAU_ASSERT!(!fi.is_null());
                    (*fi).expr
                };
                let reg = self.get_expr_local_reg(fi_expr);
                if reg >= 0 {
                    selfreg = reg as u8;
                } else {
                    selfreg = regs;
                    self.compile_expr_temp_top(fi_expr, selfreg)?;
                }
            } else if bfid < 0 {
                self.compile_expr_temp_top(expr_ref.func, regs)?;
            }

            let mut mult_call = false;
            let arg_base = regs.wrapping_add(1).wrapping_add(u8::from(expr_ref.self_));
            for (i, &arg) in args.iter().enumerate() {
                let arg_reg = arg_base.wrapping_add(i as u8);
                if i.saturating_add(1) == args.len() {
                    mult_call = self.compile_expr_temp_mult_ret(arg, arg_reg)?;
                } else {
                    self.compile_expr_temp_top(arg, arg_reg)?;
                }
            }

            self.set_debug_line_end(expr_ref.func as *mut AstNode);

            if expr_ref.self_ {
                let (fi_expr, cid, hash) = unsafe {
                    let fi_ref = &*nux_luau_ast::rtti::ast_node_as::<AstExprIndexName>(
                        expr_ref.func as *mut AstNode,
                    );
                    self.set_debug_line_location(&fi_ref.index_location);
                    let (cid, hash) = with_ast_name_bytes(fi_ref.index, |bytes| {
                        (
                            self.bytecode.add_constant_string_bytes(bytes),
                            bytecode_builder_get_string_hash_bytes(bytes) as u8,
                        )
                    });
                    (fi_ref.expr, cid, hash)
                };
                self.bytecode
                    .emit_abc(LuauOpcode::LOP_NAMECALL, regs, selfreg, hash);
                self.bytecode.emit_aux(cid as u32);
                self.hint_temporary_expr_reg_type(
                    fi_expr,
                    i32::from(selfreg),
                    LuauBytecodeType(4),
                    2,
                );
            } else if bfid >= 0 {
                let fastcall_label = self.bytecode.emit_label();
                self.bytecode
                    .emit_abc(LuauOpcode::LOP_FASTCALL, bfid as u8, 0, 0);
                self.compile_expr_temp(expr_ref.func, regs)?;
                let call_label = self.bytecode.emit_label();
                self.bytecode.patch_skip_c(fastcall_label, call_label);
            }

            let call_nargs = if mult_call {
                0
            } else {
                u8::from(expr_ref.self_)
                    .wrapping_add(args.len() as u8)
                    .wrapping_add(1)
            };
            let call_nres = if mult_ret {
                0
            } else {
                target_count.wrapping_add(1)
            };

            // C++ `canInline = currentFunction->functionDepth != 0 && !multCall && !multRet`
            if nux_luau_common::FFlag::LuauEmitCallFeedback.get()
                && bfid < 0
                && unsafe { (*self.current_function).function_depth } != 0
                && !mult_call
                && !mult_ret
            {
                let fb_slot = self.bytecode.add_fb_slot(LuauFeedbackType::LFT_CALLTARGET);
                self.bytecode
                    .emit_abc(LuauOpcode::LOP_CALLFB, regs, call_nargs, call_nres);
                self.bytecode.emit_aux(fb_slot);
            } else {
                self.bytecode
                    .emit_abc(LuauOpcode::LOP_CALL, regs, call_nargs, call_nres);
            }

            if !target_top {
                for i in 0..target_count {
                    self.bytecode.emit_abc(
                        LuauOpcode::LOP_MOVE,
                        target.wrapping_add(i),
                        regs.wrapping_add(i),
                        0,
                    );
                }
            }
        }

        self.reg_top = saved_reg_top;
        Ok(())
    }
}
