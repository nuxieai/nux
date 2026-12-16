use crate::enums::type_constant_folding::Type;
use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_expr_binary::AstExprBinary;
use nux_luau_common::enums::luau_opcode::LuauOpcode;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_expr_and_or(
        &mut self,
        expr: *mut AstExprBinary,
        target: u8,
        target_temp: bool,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        unsafe {
            let expr_ref = &*expr;
            let and_ = expr_ref.op == nux_luau_ast::records::ast_expr_binary::AstExprBinaryOp::And;
            let saved_reg_top = self.reg_top;

            'reg_scope: {
                if let Some(cl) = self.constants.find(&expr_ref.left) {
                    if cl.r#type != Type::Type_Unknown {
                        self.compile_expr(
                            if and_ == cl.is_truthful() {
                                expr_ref.right
                            } else {
                                expr_ref.left
                            },
                            target,
                            target_temp,
                        )?;
                        break 'reg_scope;
                    }
                }

                if !self.is_condition_fast(expr_ref.left) {
                    if let reg = self.get_expr_local_reg(expr_ref.right) {
                        if reg >= 0 {
                            let lr = self.compile_expr_auto(expr_ref.left)?;
                            self.bytecode.emit_abc(
                                if and_ {
                                    LuauOpcode::LOP_AND
                                } else {
                                    LuauOpcode::LOP_OR
                                },
                                target,
                                lr,
                                reg as u8,
                            );
                            break 'reg_scope;
                        }
                    }

                    let cid = self.get_constant_index(expr_ref.right)?;
                    if (0..=255).contains(&cid) {
                        let lr = self.compile_expr_auto(expr_ref.left)?;
                        self.bytecode.emit_abc(
                            if and_ {
                                LuauOpcode::LOP_ANDK
                            } else {
                                LuauOpcode::LOP_ORK
                            },
                            target,
                            lr,
                            cid as u8,
                        );
                        break 'reg_scope;
                    }
                }

                let reg = if target_temp {
                    target
                } else {
                    self.alloc_reg(expr as *mut _, 1)?
                };
                let mut skip_jump = Vec::new();
                self.compile_condition_value(expr_ref.left, &reg, &mut skip_jump, !and_)?;
                self.compile_expr_temp(expr_ref.right, reg)?;
                let move_label = self.bytecode.emit_label();
                self.patch_jumps(expr as *mut _, &skip_jump, move_label)?;

                if target != reg {
                    self.bytecode.emit_abc(LuauOpcode::LOP_MOVE, target, reg, 0);
                }
            }

            self.reg_top = saved_reg_top;
        }

        Ok(())
    }
}
