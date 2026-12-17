use crate::arena::{AstArena, ExprId};
use crate::functions::is_constant_literal::is_constant_literal;
use crate::records::ast_expr::AstExprKind;
use crate::records::ast_expr_table::ItemKind;

#[allow(non_snake_case)]
pub fn is_literal_table(arena: &AstArena, expr: ExprId) -> bool {
    let Some(AstExprKind::Table(table)) = arena.expr(expr).map(|node| node.kind) else {
        return false;
    };

    for item in arena.table_items(table.items) {
        match item.kind {
            ItemKind::General => {
                return false;
            }
            ItemKind::Record | ItemKind::List => {
                if !is_constant_literal(arena, item.value) && !is_literal_table(arena, item.value) {
                    return false;
                }
            }
        }
    }

    true
}
