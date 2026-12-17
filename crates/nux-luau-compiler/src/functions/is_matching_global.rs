use nux_luau_ast::arena::{AstArena, ExprId};
use nux_luau_ast::records::ast_expr::AstExprKind;
use nux_luau_ast::records::ast_name::AstName;
use nux_luau_ast::records::ast_name_table::AstNameTable;
use nux_luau_common::records::dense_hash_map::DenseHashMap;

use crate::enums::global::Global;
use crate::functions::get_global_state::get_global_state;

pub fn is_matching_global(
    arena: &AstArena,
    globals: &DenseHashMap<AstName, Global>,
    names: &AstNameTable,
    node: ExprId,
    name: &str,
) -> bool {
    if let Some(AstExprKind::Global(expr)) = arena.expr(node).map(|n| n.kind) {
        return get_global_state(globals, expr.name) == Global::Default
            && names.eq_str(expr.name, name);
    }

    false
}
