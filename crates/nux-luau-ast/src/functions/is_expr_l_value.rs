use crate::arena::{AstArena, ExprId};
use crate::records::ast_expr::AstExprKind;

pub fn is_expr_l_value(arena: &AstArena, expr: ExprId) -> bool {
    match arena.expr(expr).map(|node| node.kind) {
        Some(AstExprKind::Local(local_expr)) => arena
            .local(local_expr.local)
            .is_some_and(|local| !local.is_const),
        Some(AstExprKind::Global(_) | AstExprKind::IndexExpr(_) | AstExprKind::IndexName(_)) => {
            true
        }
        _ => false,
    }
}
