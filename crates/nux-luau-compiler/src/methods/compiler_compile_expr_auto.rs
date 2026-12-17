use crate::records::compiler::Compiler;
use nux_luau_ast::arena::ExprId;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_expr_auto(
        &mut self,
        node: ExprId,
    ) -> Result<u8, crate::records::compiler::CompileAbort> {
        let reg = self.get_expr_local_reg(node);
        if reg >= 0 {
            return Ok(reg as u8);
        }

        let reg = self.alloc_reg_expr(node, 1)?;
        self.compile_expr_temp(node, reg)?;
        Ok(reg)
    }
}
