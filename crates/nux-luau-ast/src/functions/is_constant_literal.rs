use crate::arena::{AstArena, ExprId};
use crate::records::ast_expr::AstExprKind;

pub fn is_constant_literal(arena: &AstArena, expr: ExprId) -> bool {
    matches!(
        arena.expr(expr).map(|node| node.kind),
        Some(
            AstExprKind::ConstantNil(_)
                | AstExprKind::ConstantBool(_)
                | AstExprKind::ConstantNumber(_)
                | AstExprKind::ConstantString(_)
        )
    )
}
