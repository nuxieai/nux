use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_expr_call::AstExprCall;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a, 'enc> Compiler<'a, 'enc> {
    #[allow(clippy::too_many_arguments)]
    pub fn compile_expr_fastcall_n(
        &mut self,
        expr: *mut AstExprCall,
        target: u8,
        target_count: u8,
        target_top: bool,
        mult_ret: bool,
        regs: u8,
        bfid: i32,
        bf_k: i32,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        let expr_ref = unsafe { &*expr };
        let call_args = expr_ref.args.as_slice();
        LUAU_ASSERT!(!expr_ref.self_);
        LUAU_ASSERT!(!call_args.is_empty());
        LUAU_ASSERT!(call_args.len() <= 3);
        LUAU_ASSERT!(if bfid
            == nux_luau_common::enums::luau_builtin_function::LuauBuiltinFunction::LBF_BIT32_EXTRACTK
                as i32
        {
            bf_k >= 0
        } else {
            bf_k < 0
        });
        LUAU_ASSERT!(target_count < 255);

        let opc = if call_args.len() == 1 {
            LuauOpcode::LOP_FASTCALL1
        } else if bf_k >= 0
            || (call_args.len() == 2 && call_args.get(1).is_some_and(|&a| self.is_constant(a)))
        {
            LuauOpcode::LOP_FASTCALL2K
        } else if call_args.len() == 2 {
            LuauOpcode::LOP_FASTCALL2
        } else {
            LuauOpcode::LOP_FASTCALL3
        };

        let mut args = [0u32; 3];
        for (i, (&arg_expr, slot)) in call_args.iter().zip(args.iter_mut()).enumerate() {
            if i > 0 && opc == LuauOpcode::LOP_FASTCALL2K {
                let cid = self.get_constant_index(arg_expr)?;
                if cid < 0 {
                    let location = unsafe { (*arg_expr).base.location };
                    return Err(self.abort_compile(
                        location,
                        core::format_args!("Exceeded constant limit; simplify the code to compile"),
                    ));
                }
                *slot = cid as u32;
            } else {
                let r = self.get_expr_local_reg(arg_expr);
                if r >= 0 {
                    *slot = r as u32;
                } else {
                    let dst = u32::from(regs).wrapping_add(1).wrapping_add(i as u32);
                    *slot = dst;
                    self.compile_expr_temp_top(arg_expr, dst as u8)?;
                }
            }
        }

        let fastcall_label = self.bytecode.emit_label();
        self.bytecode.emit_abc(opc, bfid as u8, args[0] as u8, 0);

        if opc == LuauOpcode::LOP_FASTCALL3 {
            self.bytecode.emit_aux(args[1] | (args[2] << 8));
        } else if opc != LuauOpcode::LOP_FASTCALL1 {
            self.bytecode
                .emit_aux(if bf_k >= 0 { bf_k as u32 } else { args[1] });
        }

        for (i, &arg_val) in args.iter().take(call_args.len()).enumerate() {
            let dst_reg = regs.wrapping_add(1).wrapping_add(i as u8);
            if i > 0 && opc == LuauOpcode::LOP_FASTCALL2K {
                self.emit_load_k(dst_reg, arg_val as i32);
            } else if arg_val != u32::from(dst_reg) {
                self.bytecode
                    .emit_abc(LuauOpcode::LOP_MOVE, dst_reg, arg_val as u8, 0);
            }
        }

        self.compile_expr_temp(expr_ref.func, regs)?;

        let call_label = self.bytecode.emit_label();

        if !self.bytecode.patch_skip_c(fastcall_label, call_label) {
            let location = unsafe { (*expr_ref.func).base.location };
            return Err(self.abort_compile(
                location,
                core::format_args!("Exceeded jump distance limit; simplify the code to compile"),
            ));
        }

        self.bytecode.emit_abc(
            LuauOpcode::LOP_CALL,
            regs,
            call_args.len().wrapping_add(1) as u8,
            if mult_ret {
                0
            } else {
                target_count.wrapping_add(1)
            },
        );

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

        Ok(())
    }
}
