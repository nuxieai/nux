use crate::arena::{AstArena, ExprId};
use crate::records::ast_expr::AstExprKind;

pub fn is_enough_values(arena: &AstArena, values: &[ExprId], expected: usize) -> bool {
    if let Some(&last) = values.last() {
        if matches!(
            arena.expr(last).map(|node| node.kind),
            Some(AstExprKind::Call(_) | AstExprKind::Varargs(_))
        ) {
            return true;
        }
    }
    values.len() == expected
}
