use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_expr_call::AstExprCall;
use nux_luau_ast::records::ast_expr_varargs::AstExprVarargs;
use nux_luau_ast::records::ast_node::AstNode;
use nux_luau_ast::rtti;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_expr_select_vararg(
        &mut self,
        expr: *mut AstExprCall,
        target: u8,
        target_count: u8,
        target_top: bool,
        mult_ret: bool,
        regs: u8,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        LUAU_ASSERT!(target_count == 1);
        let expr_ref = unsafe { &*expr };
        LUAU_ASSERT!(!expr_ref.self_);
        let [arg, arg_varargs] = *expr_ref.args.as_slice() else {
            LUAU_ASSERT!(false, "select(_, ...) expects 2 arguments");
            return Ok(());
        };
        LUAU_ASSERT!(
            !unsafe { rtti::ast_node_as::<AstExprVarargs>(arg_varargs as *mut AstNode) }.is_null()
        );

        let reg = self.get_expr_local_reg(arg);
        let argreg = if reg >= 0 {
            reg as u8
        } else {
            let r = regs.wrapping_add(1);
            self.compile_expr_temp_top(arg, r)?;
            r
        };

        let fastcall_label = self.bytecode.emit_label();

        self.bytecode.emit_abc(
            LuauOpcode::LOP_FASTCALL1,
            nux_luau_common::enums::luau_builtin_function::LuauBuiltinFunction::LBF_SELECT_VARARG
                as u8,
            argreg,
            0,
        );

        self.compile_expr_temp(expr_ref.func, regs)?;

        if argreg != regs.wrapping_add(1) {
            self.bytecode
                .emit_abc(LuauOpcode::LOP_MOVE, regs.wrapping_add(1), argreg, 0);
        }

        self.bytecode
            .emit_abc(LuauOpcode::LOP_GETVARARGS, regs.wrapping_add(2), 0, 0);

        let call_label = self.bytecode.emit_label();
        if !self.bytecode.patch_skip_c(fastcall_label, call_label) {
            let loc = unsafe { (*expr_ref.func).base.location };
            return Err(self.abort_compile(
                loc,
                core::format_args!("Exceeded jump distance limit; simplify the code to compile"),
            ));
        }

        self.bytecode.emit_abc(
            LuauOpcode::LOP_CALL,
            regs,
            0,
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
