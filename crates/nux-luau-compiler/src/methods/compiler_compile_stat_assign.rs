use crate::enums::kind::Kind;
use crate::records::assignment::Assignment;
use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_stat_assign::AstStatAssign;
use nux_luau_ast::records::location::Location;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_stat_assign(
        &mut self,
        location: Location,
        stat_ref: &AstStatAssign,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        let stat_vars = stat_ref.vars.as_slice();
        let stat_values = stat_ref.values.as_slice();
        let saved_reg_top = self.reg_top;

        'reg_scope: {
            if let ([var_expr], [val_expr]) = (stat_vars, stat_values) {
                let var = self.compile_l_value(*var_expr)?;
                if var.kind == Kind::Kind_Local {
                    self.compile_expr(*val_expr, var.reg, false)?;
                } else {
                    let reg = self.compile_expr_auto(*val_expr)?;
                    self.set_debug_line_ast_node(
                        *var_expr as *mut nux_luau_ast::records::ast_node::AstNode,
                    );
                    self.compile_assign(&var, reg, *var_expr)?;
                }
                break 'reg_scope;
            }

            let mut vars = Vec::with_capacity(stat_vars.len());
            for &var_expr in stat_vars {
                vars.push(Assignment {
                    lvalue: self.compile_l_value(var_expr)?,
                    conflict_reg: Assignment::kInvalidReg,
                    value_reg: Assignment::kInvalidReg,
                });
            }

            self.resolve_assign_conflicts(location, &mut vars, &stat_ref.values)?;

            let paired = stat_vars.len().min(stat_values.len());
            for (i, &value) in stat_values.iter().take(paired).enumerate() {
                if i.saturating_add(1) == stat_values.len() && stat_vars.len() > stat_values.len() {
                    let rest = stat_vars
                        .len()
                        .saturating_sub(stat_values.len())
                        .saturating_add(1) as u32;
                    let temp = self.alloc_reg_loc(location, rest)?;
                    self.compile_expr_temp_n(value, temp, rest as u8, true)?;
                    if let Some(tail) = vars.get_mut(i..) {
                        for (offset, var) in tail.iter_mut().enumerate() {
                            var.value_reg = temp.wrapping_add(offset as u8);
                        }
                    }
                } else if let Some(var) = vars.get_mut(i) {
                    if var.lvalue.kind == Kind::Kind_Local {
                        var.value_reg = if var.conflict_reg == Assignment::kInvalidReg {
                            var.lvalue.reg
                        } else {
                            var.conflict_reg
                        };
                        self.compile_expr(value, var.value_reg, false)?;
                    } else {
                        var.value_reg = self.compile_expr_auto(value)?;
                    }
                }
            }

            for &extra_val in stat_values.get(stat_vars.len()..).unwrap_or(&[]) {
                self.compile_expr_side(extra_val)?;
            }

            for (i, var) in vars.iter().enumerate() {
                LUAU_ASSERT!(var.value_reg != Assignment::kInvalidReg);
                if var.lvalue.kind != Kind::Kind_Local {
                    self.set_debug_line_location(&var.lvalue.location);
                    let target_expr = stat_vars.get(i).copied().unwrap_or(core::ptr::null_mut());
                    self.compile_assign(&var.lvalue, var.value_reg, target_expr)?;
                }
            }

            for var in vars {
                if var.lvalue.kind == Kind::Kind_Local && var.value_reg != var.lvalue.reg {
                    self.bytecode
                        .emit_abc(LuauOpcode::LOP_MOVE, var.lvalue.reg, var.value_reg, 0);
                }
            }
        }

        self.reg_top = saved_reg_top;
        Ok(())
    }
}
