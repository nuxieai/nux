use crate::arena::{AstArena, ExprId};
use crate::records::ast_expr::AstExprKind;
use crate::records::ast_name::AstName;

#[allow(non_snake_case)]
pub fn get_identifier(arena: &AstArena, node: ExprId) -> AstName {
    let Some(expr) = arena.expr(node) else {
        return AstName::new();
    };

    match expr.kind {
        AstExprKind::Global(global) => global.name,
        AstExprKind::Local(local) => arena
            .local(local.local)
            .map_or_else(AstName::new, |l| l.name),
        _ => AstName::new(),
    }
}
