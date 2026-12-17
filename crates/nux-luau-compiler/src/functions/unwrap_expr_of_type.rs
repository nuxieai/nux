use nux_luau_ast::arena::{AstArena, ExprId, FuncId};
use nux_luau_ast::records::ast_expr::AstExprKind;
use nux_luau_ast::records::ast_expr_local::AstExprLocal;
use nux_luau_ast::records::ast_expr_table::AstExprTable;

/// Unwrap surrounding `AstExprGroup` and `AstExprTypeAssertion` nodes.
pub fn unwrap_expr(arena: &AstArena, mut node: ExprId) -> ExprId {
    while let Some(expr) = arena.expr(node) {
        match expr.kind {
            AstExprKind::Group(group) => node = group.expr,
            AstExprKind::TypeAssertion(assertion) => node = assertion.expr,
            _ => break,
        }
    }
    node
}

pub fn unwrap_expr_table(arena: &AstArena, node: ExprId) -> Option<(ExprId, AstExprTable)> {
    let unwrapped = unwrap_expr(arena, node);
    match arena.expr(unwrapped)?.kind {
        AstExprKind::Table(table) => Some((unwrapped, table)),
        _ => None,
    }
}

pub fn unwrap_expr_local(arena: &AstArena, node: ExprId) -> Option<(ExprId, AstExprLocal)> {
    let unwrapped = unwrap_expr(arena, node);
    match arena.expr(unwrapped)?.kind {
        AstExprKind::Local(local) => Some((unwrapped, local)),
        _ => None,
    }
}

pub fn unwrap_expr_function(arena: &AstArena, node: ExprId) -> Option<FuncId> {
    let unwrapped = unwrap_expr(arena, node);
    match arena.expr(unwrapped)?.kind {
        AstExprKind::Function(func_id) => Some(func_id),
        _ => None,
    }
}
