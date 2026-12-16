use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_expr_global::AstExprGlobal;
use nux_luau_ast::records::ast_name::AstName;
use nux_luau_ast::records::ast_name_table::AstNameTable;
use nux_luau_ast::records::ast_node::AstNode;
use nux_luau_ast::rtti;
use nux_luau_common::records::dense_hash_map::DenseHashMap;

use crate::enums::global::Global;
use crate::functions::get_global_state::get_global_state;

pub fn is_matching_global(
    globals: &DenseHashMap<AstName, Global>,
    names: &AstNameTable,
    node: *mut AstExpr,
    name: &str,
) -> bool {
    let expr_global = unsafe { rtti::ast_node_as::<AstExprGlobal>(node as *mut AstNode) };

    if !expr_global.is_null() {
        let expr = unsafe { &*expr_global };
        return get_global_state(globals, expr.name) == Global::Default
            && names.eq_str(expr.name, name);
    }

    false
}
