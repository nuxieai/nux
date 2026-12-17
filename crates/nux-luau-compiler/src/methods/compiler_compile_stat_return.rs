use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_stat_return::AstStatReturn;
use nux_luau_ast::records::location::Location;
use nux_luau_common::enums::luau_opcode::LuauOpcode;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_stat_return(
        &mut self,
        location: Location,
        stat_ref: &AstStatReturn,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        let list = self.arena.exprs(stat_ref.list);
        if list.len() >= 255 {
            return Err(self.abort_compile(
                location,
                format_args!("Exceeded return count limit; simplify the code to compile"),
            ));
        }

        let saved_reg_top = self.reg_top;
        let mut temp = 0u8;
        let mut consecutive = false;
        let mut mult_ret = false;

        if let Some((&first, rest)) = list.split_first() {
            let reg = self.get_expr_local_reg(first);
            if reg >= 0 {
                temp = reg as u8;
                consecutive = true;
                for (offset, &expr) in rest.iter().enumerate() {
                    let expected = i32::from(temp)
                        .saturating_add(offset as i32)
                        .saturating_add(1);
                    if self.get_expr_local_reg(expr) != expected {
                        consecutive = false;
                        break;
                    }
                }
            }
        }

        if !consecutive && !list.is_empty() {
            temp = self.alloc_reg_loc(location, list.len() as u32)?;
            for (i, &expr) in list.iter().enumerate() {
                let dst = temp.wrapping_add(i as u8);
                if i.saturating_add(1) == list.len() {
                    mult_ret = self.compile_expr_temp_mult_ret(expr, dst)?;
                } else {
                    self.compile_expr_temp_top(expr, dst)?;
                }
            }
        }

        self.close_locals(0);
        if mult_ret {
            self.has_multi_ret = true;
        }
        self.bytecode.emit_abc(
            LuauOpcode::LOP_RETURN,
            temp,
            if mult_ret {
                0
            } else {
                list.len().wrapping_add(1) as u8
            },
            0,
        );

        self.reg_top = saved_reg_top;
        Ok(())
    }
}
