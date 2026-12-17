use crate::enums::type_constant_folding::Type;
use crate::records::compiler::Compiler;
use nux_luau_ast::arena::ExprId;
use nux_luau_ast::records::ast_expr::AstExprKind;
use nux_luau_ast::records::ast_expr_binary::AstExprBinary_Op;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn is_condition_fast(&self, node: ExprId) -> bool {
        let Some(expr_node) = self.arena.expr(node) else {
            return false;
        };

        if let Some(constant) = self.constants.find(&node) {
            if constant.r#type != Type::Type_Unknown {
                return true;
            }
        }

        match expr_node.kind {
            AstExprKind::Binary(binary) => matches!(
                binary.op,
                AstExprBinary_Op::And
                    | AstExprBinary_Op::Or
                    | AstExprBinary_Op::CompareNe
                    | AstExprBinary_Op::CompareEq
                    | AstExprBinary_Op::CompareLt
                    | AstExprBinary_Op::CompareLe
                    | AstExprBinary_Op::CompareGt
                    | AstExprBinary_Op::CompareGe
            ),
            AstExprKind::Group(group) => self.is_condition_fast(group.expr),
            _ => false,
        }
    }
}
