use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_expr::AstExpr;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_expr_temp_top(
        &mut self,
        node: *mut AstExpr,
        target: u8,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        let saved_reg_top = self.push_reg_scope_top(u32::from(target).saturating_add(1));
        let res = self.compile_expr_temp(node, target);
        self.reg_top = saved_reg_top;
        res
    }
}
