use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_stat_function::AstStatFunction;
use nux_luau_ast::records::location::Location;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_stat_function(
        &mut self,
        location: Location,
        stat_ref: &AstStatFunction,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        let reg = self.get_expr_local_reg(stat_ref.name);
        if reg >= 0 {
            self.compile_expr(stat_ref.func as *mut AstExpr, reg as u8, false)?;
            return Ok(());
        }

        let saved_reg_top = self.reg_top;
        let reg = self.alloc_reg_loc(location, 1)?;
        self.compile_expr_temp(stat_ref.func as *mut AstExpr, reg)?;
        let var = self.compile_l_value(stat_ref.name)?;
        self.compile_assign(&var, reg, stat_ref.name)?;
        self.reg_top = saved_reg_top;

        Ok(())
    }
}
