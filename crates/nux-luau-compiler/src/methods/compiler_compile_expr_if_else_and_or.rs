use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_common::enums::luau_opcode::LuauOpcode;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_expr_if_else_and_or(
        &mut self,
        and_: bool,
        creg: u8,
        other: *mut AstExpr,
        target: u8,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        let cid = self.get_constant_index(other)?;
        {
            if (0..=255).contains(&cid) {
                self.bytecode.emit_abc(
                    if and_ {
                        LuauOpcode::LOP_ANDK
                    } else {
                        LuauOpcode::LOP_ORK
                    },
                    target,
                    creg,
                    cid as u8,
                );
            } else {
                let saved_reg_top = self.reg_top;
                let oreg = self.compile_expr_auto(other)?;
                self.bytecode.emit_abc(
                    if and_ {
                        LuauOpcode::LOP_AND
                    } else {
                        LuauOpcode::LOP_OR
                    },
                    target,
                    creg,
                    oreg,
                );
                self.reg_top = saved_reg_top;
            }
        }

        Ok(())
    }
}
