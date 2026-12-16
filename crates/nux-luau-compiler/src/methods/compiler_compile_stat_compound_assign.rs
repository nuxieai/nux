use crate::enums::type_constant_folding::Type;
use crate::records::assignment::Assignment;
use crate::records::compiler::Compiler;
use crate::records::constant::Constant;
use crate::records::reg_scope::RegScope;
use nux_luau_ast::records::ast_expr_binary::AstExprBinaryOp;
use nux_luau_ast::records::ast_stat_compound_assign::AstStatCompoundAssign;
use nux_luau_common::enums::luau_bytecode_type::LuauBytecodeType;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_stat_compound_assign(
        &mut self,
        stat: *mut AstStatCompoundAssign,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        unsafe {
            let stat_ref = &*stat;
            let mut rs = self.reg_scope_compiler();
            let var = self.compile_l_value(stat_ref.var, &mut rs)?;
            let target = if var.kind == crate::enums::kind::Kind::Kind_Local {
                var.reg
            } else {
                self.alloc_reg(stat as *mut _, 1)?
            };

            match stat_ref.op {
                AstExprBinaryOp::Add
                | AstExprBinaryOp::Sub
                | AstExprBinaryOp::Mul
                | AstExprBinaryOp::Div
                | AstExprBinaryOp::FloorDiv
                | AstExprBinaryOp::Mod
                | AstExprBinaryOp::Pow => {
                    if var.kind != crate::enums::kind::Kind::Kind_Local {
                        self.compile_l_value_use(&var, target, false, stat_ref.var)?;
                    }
                    let rc = self.get_constant_number(stat_ref.value)?;
                    if (0..=255).contains(&rc) {
                        self.bytecode.emit_abc(
                            self.get_binary_op_arith(stat_ref.op, true),
                            target,
                            target,
                            rc as u8,
                        );
                    } else {
                        let rr = self.compile_expr_auto(stat_ref.value, &mut rs)?;
                        self.bytecode.emit_abc(
                            self.get_binary_op_arith(stat_ref.op, false),
                            target,
                            target,
                            rr,
                        );
                        if var.kind != crate::enums::kind::Kind::Kind_Local {
                            self.hint_temporary_reg_type(
                                stat_ref.var,
                                target as i32,
                                LuauBytecodeType(2),
                                1,
                            );
                        }
                        self.hint_temporary_expr_reg_type(
                            stat_ref.value,
                            rr as i32,
                            LuauBytecodeType(2),
                            1,
                        );
                    }
                }
                AstExprBinaryOp::Concat => {
                    let mut args = vec![stat_ref.value];
                    self.unroll_concats(&mut args);
                    let regs =
                        self.alloc_reg(stat as *mut _, 1usize.saturating_add(args.len()) as u32)?;
                    self.compile_l_value_use(&var, regs, false, stat_ref.var)?;
                    for (i, &arg) in args.iter().enumerate() {
                        if nux_luau_common::FFlag::LuauCompileConcatTargetTop.get() {
                            self.compile_expr_temp_top(
                                arg,
                                regs.wrapping_add(1).wrapping_add(i as u8),
                            )?;
                        } else {
                            self.compile_expr_temp(
                                arg,
                                regs.wrapping_add(1).wrapping_add(i as u8),
                            )?;
                        }
                    }
                    self.bytecode.emit_abc(
                        LuauOpcode::LOP_CONCAT,
                        target,
                        regs,
                        regs.wrapping_add(args.len() as u8),
                    );
                }
                _ => LUAU_ASSERT!(false),
            }

            if var.kind != crate::enums::kind::Kind::Kind_Local {
                self.compile_assign(&var, target, stat_ref.var)?;
            }
        }

        Ok(())
    }
}
