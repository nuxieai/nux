use crate::records::compiler::Compiler;
use nux_luau_ast::arena::ExprId;
use nux_luau_ast::records::ast_expr::AstExprKind;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_expr_temp_mult_ret(
        &mut self,
        node_id: ExprId,
        target: u8,
    ) -> Result<bool, crate::records::compiler::CompileAbort> {
        let Some(&node) = self.arena.expr(node_id) else {
            return Ok(false);
        };
        match node.kind {
            AstExprKind::Call(call_id) => {
                if self.options.optimization_level >= 2 && !self.is_expr_mult_ret(node_id) {
                    self.compile_expr_temp(node_id, target)?;
                    return Ok(false);
                }
                if let Some(&expr_call) = self.arena.expr_call(call_id) {
                    let saved_reg_top = self.push_reg_scope_top(u32::from(target));
                    let res = self.compile_expr_call(
                        node_id,
                        node.location,
                        &expr_call,
                        target,
                        0,
                        true,
                        true,
                    );
                    self.reg_top = saved_reg_top;
                    res?;
                }
                Ok(true)
            }
            AstExprKind::Varargs(_) => {
                let saved_reg_top = self.push_reg_scope_top(u32::from(target));
                self.compile_expr_varargs(node.location, target, 0, true);
                self.reg_top = saved_reg_top;
                Ok(true)
            }
            _ => {
                self.compile_expr_temp(node_id, target)?;
                Ok(false)
            }
        }
    }
}
