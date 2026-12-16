use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_expr_call::AstExprCall;
use nux_luau_ast::records::ast_expr_varargs::AstExprVarargs;
use nux_luau_ast::rtti;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_expr_temp_mult_ret(
        &mut self,
        node: *mut AstExpr,
        target: u8,
    ) -> Result<bool, crate::records::compiler::CompileAbort> {
        Ok(unsafe {
            let expr = rtti::ast_node_as::<AstExprCall>(node as *mut _);
            if !expr.is_null() {
                if self.options.optimization_level >= 2 && !self.is_expr_mult_ret(node) {
                    self.compile_expr_temp(node, target)?;
                    return Ok(false);
                }
                let saved_reg_top = self.push_reg_scope_top(u32::from(target));
                let res = self.compile_expr_call(expr, target, 0, true, true);
                self.reg_top = saved_reg_top;
                res?;
                return Ok(true);
            } else {
                let expr = rtti::ast_node_as::<AstExprVarargs>(node as *mut _);
                if !expr.is_null() {
                    let saved_reg_top = self.push_reg_scope_top(u32::from(target));
                    self.compile_expr_varargs(expr, target, 0, true);
                    self.reg_top = saved_reg_top;
                    return Ok(true);
                } else {
                    self.compile_expr_temp(node, target)?;
                    return Ok(false);
                }
            }
        })
    }
}
