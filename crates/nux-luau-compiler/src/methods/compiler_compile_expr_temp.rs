use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_expr::AstExpr;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_expr_temp(
        &mut self,
        node: *mut AstExpr,
        target: u8,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        self.compile_expr(node, target, true)?;

        Ok(())
    }
}
