use crate::enums::type_constant_folding::Type;
use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_expr_binary::{AstExprBinary, AstExprBinaryOp};
use nux_luau_ast::records::ast_expr_group::AstExprGroup;
use nux_luau_ast::records::ast_expr_unary::{AstExprUnary, AstExprUnaryOp};
use nux_luau_ast::rtti;
use nux_luau_common::enums::luau_opcode::LuauOpcode;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_condition_value(
        &mut self,
        node: *mut AstExpr,
        target: *const u8,
        skip_jump: &mut Vec<usize>,
        only_truth: bool,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        let target_reg = unsafe { target.as_ref().copied() };

        if let Some(cv) = self.constants.find(&node) {
            if cv.r#type != Type::Type_Unknown {
                if cv.is_truthful() == only_truth {
                    if let Some(treg) = target_reg {
                        self.compile_expr_temp(node, treg)?;
                    }
                    skip_jump.push(self.bytecode.emit_label());
                    self.bytecode.emit_ad(LuauOpcode::LOP_JUMP, 0, 0);
                }
                return Ok(());
            }
        }

        if let Some(expr_ref) =
            unsafe { rtti::ast_node_as::<AstExprBinary>(node as *mut _).as_ref() }
        {
            match expr_ref.op {
                AstExprBinaryOp::And | AstExprBinaryOp::Or => {
                    if only_truth == (expr_ref.op == AstExprBinaryOp::And) {
                        let mut else_jump = Vec::new();
                        self.compile_condition_value(
                            expr_ref.left,
                            core::ptr::null(),
                            &mut else_jump,
                            !only_truth,
                        )?;
                        self.compile_condition_value(
                            expr_ref.right,
                            target,
                            skip_jump,
                            only_truth,
                        )?;
                        let else_label = self.bytecode.emit_label();
                        self.patch_jumps(node as *mut _, &else_jump, else_label)?;
                    } else {
                        self.compile_condition_value(expr_ref.left, target, skip_jump, only_truth)?;
                        self.compile_condition_value(
                            expr_ref.right,
                            target,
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
                    let expr_ptr = expr_ref as *const AstExprBinary as *mut AstExprBinary;
                    let jump_label = self.compile_compare_jump(expr_ptr, !only_truth)?;
                    skip_jump.push(jump_label);
                    return Ok(());
                }
                _ => {}
            }
        }

        if let Some(expr_ref) =
            unsafe { rtti::ast_node_as::<AstExprUnary>(node as *mut _).as_ref() }
        {
            if target_reg.is_none() && expr_ref.op == AstExprUnaryOp::Not {
                self.compile_condition_value(expr_ref.expr, target, skip_jump, !only_truth)?;
                return Ok(());
            }
        }

        if let Some(expr_ref) =
            unsafe { rtti::ast_node_as::<AstExprGroup>(node as *mut _).as_ref() }
        {
            self.compile_condition_value(expr_ref.expr, target, skip_jump, only_truth)?;
            return Ok(());
        }

        let saved_reg_top = self.reg_top;
        let reg = if let Some(treg) = target_reg {
            self.compile_expr_temp(node, treg)?;
            treg
        } else {
            self.compile_expr_auto(node)?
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
