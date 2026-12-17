use crate::records::compiler::Compiler;
use nux_luau_ast::records::location::Location;
use nux_luau_common::enums::luau_opcode::LuauOpcode;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn get_export_table_reg(
        &mut self,
        location: Location,
    ) -> Result<u8, crate::records::compiler::CompileAbort> {
        let export_local = self.exports.export_table_local_id;
        let reg = self.get_local_reg(export_local);
        if reg >= 0 {
            return Ok(reg as u8);
        }

        let upval = self.get_upval(export_local)?;
        let reg = self.alloc_reg_loc(location, 1)?;
        {
            self.bytecode
                .emit_abc(LuauOpcode::LOP_GETUPVAL, reg, upval, 0);
        }
        Ok(reg)
    }
}
