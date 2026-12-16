use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_array::AstArray;
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_expr_list_temp(
        &mut self,
        list: &AstArray<*mut AstExpr>,
        target: u8,
        target_count: u8,
        target_top: bool,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        LUAU_ASSERT!(
            !target_top
                || u32::from(target).saturating_add(u32::from(target_count)) == self.reg_top
        );

        let exprs = list.as_slice();
        let tc = usize::from(target_count);

        if exprs.len() == tc {
            for (i, &expr) in exprs.iter().enumerate() {
                self.compile_expr_temp(expr, target.wrapping_add(i as u8))?;
            }
        } else if exprs.len() > tc {
            for (i, &expr) in exprs.iter().take(tc).enumerate() {
                self.compile_expr_temp(expr, target.wrapping_add(i as u8))?;
            }

            for &expr in exprs.iter().skip(tc) {
                self.compile_expr_side(expr)?;
            }
        } else if let Some((&last_expr, init)) = exprs.split_last() {
            for (i, &expr) in init.iter().enumerate() {
                self.compile_expr_temp(expr, target.wrapping_add(i as u8))?;
            }

            let init_len = init.len() as u8;
            self.compile_expr_temp_n(
                last_expr,
                target.wrapping_add(init_len),
                target_count.wrapping_sub(init_len),
                target_top,
            )?;
        } else {
            for i in 0..target_count {
                self.bytecode
                    .emit_abc(LuauOpcode::LOP_LOADNIL, target.wrapping_add(i), 0, 0);
            }
        }

        Ok(())
    }
}
