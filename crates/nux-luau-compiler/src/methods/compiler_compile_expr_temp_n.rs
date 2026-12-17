use crate::records::compiler::Compiler;
use nux_luau_ast::arena::ExprId;
use nux_luau_ast::records::ast_expr::AstExprKind;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_expr_temp_n(
        &mut self,
        node_id: ExprId,
        target: u8,
        target_count: u8,
        target_top: bool,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        LUAU_ASSERT!(
            !target_top
                || u32::from(target).saturating_add(u32::from(target_count)) == self.reg_top
        );

        let location = self.arena.expr_location(node_id);
        if target_count == 255 {
            return Err(self.abort_compile(
                location,
                core::format_args!("Exceeded result count limit; simplify the code to compile"),
            ));
        }

        match self.arena.expr(node_id).map(|n| n.kind) {
            Some(AstExprKind::Call(call_id)) => {
                if let Some(&expr_call) = self.arena.expr_call(call_id) {
                    self.compile_expr_call(
                        node_id,
                        location,
                        &expr_call,
                        target,
                        target_count,
                        target_top,
                        false,
                    )?;
                }
                return Ok(());
            }
            Some(AstExprKind::Varargs(_)) => {
                self.compile_expr_varargs(location, target, target_count, false);
                return Ok(());
            }
            _ => {}
        }

        self.compile_expr_temp(node_id, target)?;

        for i in 1..target_count {
            self.bytecode
                .emit_abc(LuauOpcode::LOP_LOADNIL, target.wrapping_add(i), 0, 0);
        }

        Ok(())
    }
}
