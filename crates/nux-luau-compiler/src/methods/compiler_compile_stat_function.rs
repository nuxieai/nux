use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_stat_function::AstStatFunction;
use nux_luau_ast::records::location::Location;
use nux_luau_common::enums::luau_opcode::LuauOpcode;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_stat_function(
        &mut self,
        location: Location,
        stat_ref: &AstStatFunction,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        let func_loc = self.arena.func_location(stat_ref.func);
        let reg = self.get_expr_local_reg(stat_ref.name);
        if reg >= 0 {
            self.set_debug_line_location(&func_loc);
            if self.options.coverage_level >= 2 {
                self.bytecode.emit_abc(LuauOpcode::LOP_COVERAGE, 0, 0, 0);
            }
            self.compile_expr_function(stat_ref.func, reg as u8)?;
            return Ok(());
        }

        let saved_reg_top = self.reg_top;
        let reg = self.alloc_reg_loc(location, 1)?;
        self.set_debug_line_location(&func_loc);
        if self.options.coverage_level >= 2 {
            self.bytecode.emit_abc(LuauOpcode::LOP_COVERAGE, 0, 0, 0);
        }
        self.compile_expr_function(stat_ref.func, reg)?;
        let var = self.compile_l_value(stat_ref.name)?;
        self.compile_assign(&var, reg, stat_ref.name)?;
        self.reg_top = saved_reg_top;

        Ok(())
    }
}
