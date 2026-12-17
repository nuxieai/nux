use nux_luau_ast::arena::AstArena;
use nux_luau_ast::records::ast_expr::AstExprKind;
use nux_luau_ast::records::ast_expr_index_name::AstExprIndexName;
use nux_luau_ast::records::ast_name::AstName;
use nux_luau_ast::records::ast_name_table::AstNameTable;
use nux_luau_common::records::dense_hash_map::DenseHashMap;

use crate::enums::global::Global;
use crate::functions::get_global_state::get_global_state;

pub fn is_matching_global_member(
    arena: &AstArena,
    globals: &DenseHashMap<AstName, Global>,
    names: &AstNameTable,
    expr: &AstExprIndexName,
    library: &str,
    member: &str,
) -> bool {
    if let Some(AstExprKind::Global(object)) = arena.expr(expr.expr).map(|n| n.kind) {
        return get_global_state(globals, object.name) == Global::Default
            && names.eq_str(object.name, library)
            && names.eq_str(expr.index, member);
    }

    false
}
