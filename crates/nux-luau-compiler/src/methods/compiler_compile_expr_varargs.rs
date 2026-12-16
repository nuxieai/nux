use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_expr_varargs::AstExprVarargs;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_expr_varargs(
        &mut self,
        expr: *mut AstExprVarargs,
        target: u8,
        target_count: u8,
        mult_ret: bool,
    ) {
        LUAU_ASSERT!(target_count < 255);
        LUAU_ASSERT!(
            !mult_ret || u32::from(target).saturating_add(u32::from(target_count)) == self.reg_top
        );

        self.set_debug_line_ast_node(expr as *mut nux_luau_ast::records::ast_node::AstNode);

        {
            let bytecode = &mut *self.bytecode;
            bytecode.emit_abc(
                LuauOpcode::LOP_GETVARARGS,
                target,
                if mult_ret {
                    0
                } else {
                    target_count.wrapping_add(1)
                },
                0,
            );
        }
    }
}
