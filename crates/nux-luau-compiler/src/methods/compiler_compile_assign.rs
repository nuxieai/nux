use crate::records::compiler::Compiler;
use crate::records::l_value::LValue;
use nux_luau_ast::arena::ExprId;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_assign(
        &mut self,
        lv: &LValue,
        source: u8,
        target_expr: ExprId,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        self.compile_l_value_use(lv, source, true, target_expr)?;

        Ok(())
    }
}
