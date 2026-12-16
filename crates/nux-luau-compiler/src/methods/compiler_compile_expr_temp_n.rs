use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_expr_call::AstExprCall;
use nux_luau_ast::records::ast_expr_varargs::AstExprVarargs;
use nux_luau_ast::records::ast_node::AstNode;
use nux_luau_ast::rtti;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_expr_temp_n(
        &mut self,
        node: *mut AstExpr,
        target: u8,
        target_count: u8,
        target_top: bool,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        LUAU_ASSERT!(
            !target_top
                || u32::from(target).saturating_add(u32::from(target_count)) == self.reg_top
        );

        if target_count == 255 {
            let location = unsafe { (*node).base.location };
            return Err(self.abort_compile(
                location,
                core::format_args!("Exceeded result count limit; simplify the code to compile"),
            ));
        }

        let expr_call = unsafe { rtti::ast_node_as::<AstExprCall>(node as *mut AstNode) };
        if !expr_call.is_null() {
            self.compile_expr_call(expr_call, target, target_count, target_top, false)?;
            return Ok(());
        }

        let expr_varargs = unsafe { rtti::ast_node_as::<AstExprVarargs>(node as *mut AstNode) };
        if !expr_varargs.is_null() {
            self.compile_expr_varargs(expr_varargs, target, target_count, false);
            return Ok(());
        }

        self.compile_expr_temp(node, target)?;

        for i in 1..target_count {
            {
                let bytecode = &mut *self.bytecode;
                bytecode.emit_abc(LuauOpcode::LOP_LOADNIL, target.wrapping_add(i), 0, 0);
            }
        }

        Ok(())
    }
}
