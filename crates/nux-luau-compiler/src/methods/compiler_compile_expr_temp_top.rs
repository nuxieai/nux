use crate::records::compiler::Compiler;
use crate::records::reg_scope::RegScope;
use nux_luau_ast::records::ast_expr::AstExpr;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_expr_temp_top(
        &mut self,
        node: *mut AstExpr,
        target: u8,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        let mut rs = self.reg_scope_compiler_i32(u32::from(target).saturating_add(1));
        self.compile_expr_temp(node, target)?;

        Ok(())
    }
}
