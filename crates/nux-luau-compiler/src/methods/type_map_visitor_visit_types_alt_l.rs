use crate::records::type_map_visitor::TypeMapVisitor;
use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_expr_binary::{AstExprBinary, AstExprBinaryOp};
use nux_luau_ast::records::ast_type::AstType;
use nux_luau_common::enums::luau_bytecode_type::{LBC_TYPE_NUMBER, LBC_TYPE_VECTOR};

impl TypeMapVisitor<'_, '_> {
    pub fn visit_ast_expr_binary(&mut self, node: *mut AstExprBinary) -> bool {
        let Some(node_ref) = (unsafe { node.as_ref() }) else {
            return false;
        };

        let left = node_ref.left;
        let right = node_ref.right;

        unsafe {
            nux_luau_ast::visit::ast_expr_visit(left, self);
            nux_luau_ast::visit::ast_expr_visit(right, self);
        }

        let op = node_ref.op;

        if matches!(
            op,
            AstExprBinaryOp::CompareNe
                | AstExprBinaryOp::CompareEq
                | AstExprBinaryOp::CompareLt
                | AstExprBinaryOp::CompareLe
                | AstExprBinaryOp::CompareGt
                | AstExprBinaryOp::CompareGe
        ) {
            self.record_resolved_type_ast_expr_ast_type(
                node as *mut AstExpr,
                &self.builtin_types.boolean_type as *const _ as *const AstType,
            );
            return false;
        }

        if matches!(
            op,
            AstExprBinaryOp::Concat | AstExprBinaryOp::And | AstExprBinaryOp::Or
        ) {
            return false;
        }

        let (Some(&left_type), Some(&left_bc_type)) =
            (self.resolved_exprs.find(&left), self.expr_types.find(&left))
        else {
            return false;
        };
        let (Some(&right_type), Some(&right_bc_type)) = (
            self.resolved_exprs.find(&right),
            self.expr_types.find(&right),
        ) else {
            return false;
        };

        if left_bc_type == LBC_TYPE_VECTOR
            || (left_bc_type == LBC_TYPE_NUMBER && right_bc_type == LBC_TYPE_NUMBER)
        {
            self.record_resolved_type_ast_expr_ast_type(node as *mut AstExpr, left_type);
        } else if right_bc_type == LBC_TYPE_VECTOR {
            self.record_resolved_type_ast_expr_ast_type(node as *mut AstExpr, right_type);
        }

        false
    }
}
