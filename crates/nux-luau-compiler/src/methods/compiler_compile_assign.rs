use crate::records::compiler::Compiler;
use crate::records::l_value::LValue;
use nux_luau_ast::records::ast_expr::AstExpr;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_assign(
        &mut self,
        lv: &LValue,
        source: u8,
        target_expr: *mut AstExpr,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        self.compile_l_value_use(lv, source, true, target_expr)?;

        Ok(())
    }
}
