use crate::enums::type_constant_folding::Type;
use crate::records::compiler::Compiler;
use alloc::vec::Vec;
use nux_luau_ast::arena::ExprId;
use nux_luau_ast::records::ast_expr::AstExprKind;
use nux_luau_ast::records::ast_expr_binary::AstExprBinaryOp;
use nux_luau_ast::records::ast_expr_unary::AstExprUnaryOp;
use nux_luau_common::enums::luau_opcode::LuauOpcode;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_condition_value(
        &mut self,
        node_id: ExprId,
        target_reg: Option<u8>,
        skip_jump: &mut Vec<usize>,
        only_truth: bool,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        if let Some(cv) = self.constants.find(&node_id) {
            if cv.r#type != Type::Type_Unknown {
                if cv.is_truthful() == only_truth {
                    if let Some(treg) = target_reg {
                        self.compile_expr_temp(node_id, treg)?;
                    }
                    skip_jump.push(self.bytecode.emit_label());
                    self.bytecode.emit_ad(LuauOpcode::LOP_JUMP, 0, 0);
                }
                return Ok(());
            }
        }

        if let Some(&node) = self.arena.expr(node_id) {
            match node.kind {
                AstExprKind::Binary(expr_ref) => match expr_ref.op {
                    AstExprBinaryOp::And | AstExprBinaryOp::Or => {
                        if only_truth == (expr_ref.op == AstExprBinaryOp::And) {
                            let mut else_jump = Vec::new();
                            self.compile_condition_value(
                                expr_ref.left,
                                None,
                                &mut else_jump,
                                !only_truth,
                            )?;
                            self.compile_condition_value(
                                expr_ref.right,
                                target_reg,
                                skip_jump,
                                only_truth,
                            )?;
                            let else_label = self.bytecode.emit_label();
                            self.patch_jumps_loc(node.location, &else_jump, else_label)?;
                        } else {
                            self.compile_condition_value(
                                expr_ref.left,
                                target_reg,
                                skip_jump,
                                only_truth,
                            )?;
                            self.compile_condition_value(
                                expr_ref.right,
                                target_reg,
                                skip_jump,
                                only_truth,
                            )?;
                        }
                        return Ok(());
                    }
                    AstExprBinaryOp::CompareNe
                    | AstExprBinaryOp::CompareEq
                    | AstExprBinaryOp::CompareLt
                    | AstExprBinaryOp::CompareLe
                    | AstExprBinaryOp::CompareGt
                    | AstExprBinaryOp::CompareGe => {
                        if let Some(treg) = target_reg {
                            self.bytecode.emit_abc(
                                LuauOpcode::LOP_LOADB,
                                treg,
                                u8::from(only_truth),
                                0,
                            );
                        }
                        let jump_label =
                            self.compile_compare_jump(node.location, &expr_ref, !only_truth)?;
                        skip_jump.push(jump_label);
                        return Ok(());
                    }
                    _ => {}
                },
                AstExprKind::Unary(expr_ref) => {
                    if target_reg.is_none() && expr_ref.op == AstExprUnaryOp::Not {
                        self.compile_condition_value(
                            expr_ref.expr,
                            target_reg,
                            skip_jump,
                            !only_truth,
                        )?;
                        return Ok(());
                    }
                }
                AstExprKind::Group(expr_ref) => {
                    self.compile_condition_value(expr_ref.expr, target_reg, skip_jump, only_truth)?;
                    return Ok(());
                }
                _ => {}
            }
        }

        let saved_reg_top = self.reg_top;
        let reg = if let Some(treg) = target_reg {
            self.compile_expr_temp(node_id, treg)?;
            treg
        } else {
            self.compile_expr_auto(node_id)?
        };

        skip_jump.push(self.bytecode.emit_label());
        self.bytecode.emit_ad(
            if only_truth {
                LuauOpcode::LOP_JUMPIF
            } else {
                LuauOpcode::LOP_JUMPIFNOT
            },
            reg,
            0,
        );

        self.reg_top = saved_reg_top;
        Ok(())
    }
}
